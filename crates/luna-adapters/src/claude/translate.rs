//! Tradutor do stream-json do Claude Code -> eventos do Luna, sem E/S.
//!
//! Protocolo lido em `sdk.d.ts` do pacote `@anthropic-ai/claude-agent-sdk` 0.3.333
//! (so leitura; nada foi copiado). Permissoes via `control_request` (`can_use_tool`) ->
//! `control_response`.

use crate::{question, Error, Result};
use luna_protocol::{
    api::{ModelInfo, QuestionAnswer, QuestionRespondOutcome},
    CommandInfo, CommandSource, Decision, Event, Question, QuestionOption, QuestionOutcome, Role, State,
};
use serde_json::{json, Value};
use std::collections::HashMap;

const CLI: &str = "claude";

/// `request_id` do `initialize` enviado no início da sessão para listar os comandos.
pub const COMMANDS_INIT_ID: &str = "commands-init";

/// Sufixos que o Claude Code acrescenta à descrição do comando, com a origem que eles indicam.
const SOURCE_SUFFIXES: [(&str, CommandSource); 3] = [
    (" (user)", CommandSource::Global),
    (" (claude.ai sync)", CommandSource::Global),
    (" (project)", CommandSource::Project),
];

struct PendingPerm {
    input: Value,
    suggestions: Value,
}

/// `AskUserQuestion` aguardando resposta. O `input` original fica guardado para montar o `updatedInput`.
/// Fica em mapa proprio: um id de pergunta nunca e respondido por `permission.respond`.
struct PendingQuestion {
    input: Value,
    questions: Vec<Question>,
}

/// Resultado de processar uma linha JSON vinda do stdout do Claude.
#[derive(Debug, PartialEq)]
pub struct LineOutcome {
    pub events: Vec<Event>,
    /// Resposta que o adaptador deve enviar de volta (ex.: erro para `control_request` nao suportado).
    pub reply: Option<Value>,
}

/// Resposta a enviar ao Claude depois de uma decisao do usuario (permissao ou pergunta).
#[derive(Debug, PartialEq)]
pub struct ControlReply {
    pub payload: Value,
    pub events: Vec<Event>,
}

#[derive(Default)]
pub struct Translator {
    msg_id: String,
    active_text_id: Option<String>,
    perms: HashMap<String, PendingPerm>,
    questions: HashMap<String, PendingQuestion>,
    /// Ocupacao real de tokens da ultima mensagem `assistant` do turno atual (evita soma cumulativa de `result.usage`).
    last_turn_usage: Option<u64>,
    last_model_limit: Option<u64>,
    /// Janelas efetivas configuradas pelo Claude Code em `~/.claude.json` (`tengu_glimmering_blanket.windows`).
    model_windows: HashMap<String, u64>,
}

impl Translator {
    pub fn new() -> Self {
        let model_windows = default_claude_json_path()
            .as_deref()
            .map(load_claude_model_windows)
            .unwrap_or_default();
        Self { model_windows, ..Self::default() }
    }

    #[cfg(test)]
    fn with_model_windows(model_windows: HashMap<String, u64>) -> Self {
        Self { model_windows, ..Self::default() }
    }

    /// Extrai modelos da resposta `control_response` (`subtype: "initialize"`) do Claude Code.
    /// Ordena modelos primarios primeiro e depois os marcados com `overflow: true`.
    pub fn models_from_initialize(v: &Value) -> Result<Vec<ModelInfo>> {
        let models = v["response"]["response"]["models"]
            .as_array()
            .or_else(|| v["models"].as_array())
            .ok_or_else(|| Error::Protocol(format!("initialize sem models: {v}")))?;

        let mut primary = Vec::new();
        let mut overflow = Vec::new();
        for item in models {
            let Some(id) = item["value"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let name = item["displayName"].as_str().filter(|s| !s.is_empty()).unwrap_or(id).to_string();
            let supports_effort = item["supportsEffort"].as_bool().unwrap_or(false);
            let efforts = if supports_effort {
                item["supportedEffortLevels"]
                    .as_array()
                    .map(|arr| arr.iter().filter_map(|e| e.as_str().map(str::to_string)).collect())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let info = ModelInfo { id: id.to_string(), name, default: id == "default", efforts };
            if item["overflow"].as_bool().unwrap_or(false) {
                overflow.push(info);
            } else {
                primary.push(info);
            }
        }
        primary.extend(overflow);
        if primary.is_empty() {
            return Err(Error::Protocol("initialize devolveu lista de modelos vazia".into()));
        }
        if !primary.iter().any(|m| m.default) {
            primary[0].default = true;
        }
        Ok(primary)
    }

    /// Lista de comandos da resposta ao `initialize`. Sem campo `commands`, a lista e vazia.
    /// Entradas sem `name` sao ignoradas.
    pub fn commands_from_initialize(v: &Value) -> Vec<CommandInfo> {
        let Some(items) = v["response"]["response"]["commands"].as_array() else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let name = item["name"].as_str().filter(|n| !n.is_empty())?;
                let (description, source) = split_source(&s(&item["description"]));
                let hint = item["argumentHint"].as_str().filter(|h| !h.trim().is_empty()).map(str::to_string);
                Some(CommandInfo { name: name.to_string(), description, hint, source })
            })
            .collect()
    }

    /// O usuario enviou um prompt: comeca um turno.
    pub fn begin_turn(&mut self) -> Vec<Event> {
        vec![Event::Status { state: State::Working, detail: None }]
    }

    /// Processa uma linha JSON vinda do stdout do Claude.
    pub fn on_line(&mut self, line: &str) -> LineOutcome {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return LineOutcome {
                events: vec![Event::Raw { cli: CLI.into(), payload: json!({ "garbage": line }) }],
                reply: None,
            };
        };
        self.on_value(&v)
    }

    /// Processa uma mensagem JSON ja parseada do Claude.
    pub fn on_value(&mut self, v: &Value) -> LineOutcome {
        match v["type"].as_str() {
            Some("control_request") => self.on_control_request(v),
            Some("control_cancel_request") => {
                let id = v["request_id"].as_str().unwrap_or_default().to_string();
                let events = if self.perms.remove(&id).is_some() {
                    vec![Event::PermissionResolved { id, decision: "cancelled".into() }]
                } else if self.questions.remove(&id).is_some() {
                    vec![Event::QuestionResolved { id, outcome: QuestionOutcome::Cancelled }]
                } else {
                    vec![]
                };
                LineOutcome { events, reply: None }
            }
            Some("control_response") if v["response"]["request_id"] == COMMANDS_INIT_ID => {
                LineOutcome { events: commands_event(v).into_iter().collect(), reply: None }
            }
            _ => LineOutcome { events: self.map_message(v), reply: None },
        }
    }

    fn on_control_request(&mut self, v: &Value) -> LineOutcome {
        let id = v["request_id"].as_str().unwrap_or_default().to_string();
        let req = &v["request"];
        if req["subtype"] == "can_use_tool" && req["tool_name"] == "AskUserQuestion" {
            return self.on_ask_user_question(id, req, v);
        }
        match map_permission_request(req) {
            Some((tool, detail)) => {
                self.perms.insert(
                    id.clone(),
                    PendingPerm {
                        input: req["input"].clone(),
                        suggestions: req.get("permission_suggestions").cloned().unwrap_or(json!([])),
                    },
                );
                LineOutcome {
                    events: vec![
                        Event::PermissionRequested {
                            id,
                            tool,
                            detail,
                            options: ["approve", "approve_session", "deny", "cancel"].map(String::from).to_vec(),
                        },
                        Event::Status { state: State::WaitingPermission, detail: None },
                    ],
                    reply: None,
                }
            }
            None => LineOutcome {
                events: vec![raw(v)],
                reply: Some(json!({
                    "type": "control_response",
                    "response": { "subtype": "error", "request_id": id, "error": "nao suportado pelo Luna" }
                })),
            },
        }
    }

    /// `AskUserQuestion` nunca e permissao: vira `question_requested`. Entrada ilegivel e negada sozinha, com raw.
    fn on_ask_user_question(&mut self, id: String, req: &Value, v: &Value) -> LineOutcome {
        let input = req["input"].clone();
        match parse_questions(&input) {
            Some(questions) => {
                self.questions.insert(id.clone(), PendingQuestion { input, questions: questions.clone() });
                LineOutcome {
                    events: vec![
                        Event::QuestionRequested { id, questions },
                        Event::Status { state: State::WaitingPermission, detail: None },
                    ],
                    reply: None,
                }
            }
            None => LineOutcome {
                events: vec![raw(v)],
                reply: Some(control_response(&id, json!({ "behavior": "deny", "message": "Perguntas ilegiveis no Luna" }))),
            },
        }
    }

    /// Decisao do usuario sobre um pedido de permissao pendente (nunca sobre uma pergunta).
    pub fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<ControlReply> {
        let p = self
            .perms
            .remove(id)
            .ok_or_else(|| Error::State(format!("pedido de permissao desconhecido: {id}")))?;
        let result = match decision {
            Decision::Approve => json!({ "behavior": "allow", "updatedInput": p.input }),
            Decision::ApproveForSession => json!({ "behavior": "allow", "updatedInput": p.input, "updatedPermissions": p.suggestions }),
            Decision::Deny => json!({ "behavior": "deny", "message": "Negado pelo usuario no Luna" }),
            Decision::Cancel => json!({ "behavior": "deny", "message": "Cancelado pelo usuario no Luna", "interrupt": true }),
        };
        Ok(ControlReply {
            payload: control_response(id, result),
            events: vec![
                Event::PermissionResolved { id: id.into(), decision: decision.as_str().into() },
                Event::Status { state: State::Working, detail: None },
            ],
        })
    }

    /// Resposta do usuario a uma `AskUserQuestion`. Valida tudo antes: resposta invalida devolve erro e a
    /// pergunta segue pendente. So uma resposta valida sai como `allow`, com `answers` no `updatedInput`.
    pub fn respond_question(&mut self, id: &str, outcome: QuestionRespondOutcome, answers: &[QuestionAnswer]) -> Result<ControlReply> {
        let pending = self
            .questions
            .get(id)
            .ok_or_else(|| Error::State(format!("pergunta desconhecida: {id}")))?;
        let texts = question::validate(&pending.questions, outcome, answers)?;
        let (result, resolved) = match outcome {
            QuestionRespondOutcome::Answered => {
                let mapa: serde_json::Map<String, Value> =
                    pending.questions.iter().zip(texts).map(|(q, t)| (q.question.clone(), Value::String(t))).collect();
                let mut updated = pending.input.clone();
                updated["answers"] = Value::Object(mapa);
                (json!({ "behavior": "allow", "updatedInput": updated }), QuestionOutcome::Answered)
            }
            QuestionRespondOutcome::Dismissed => (
                json!({ "behavior": "deny", "message": "Pergunta recusada pelo usuario no Luna" }),
                QuestionOutcome::Dismissed,
            ),
        };
        self.questions.remove(id);
        Ok(ControlReply {
            payload: control_response(id, result),
            events: vec![
                Event::QuestionResolved { id: id.into(), outcome: resolved },
                Event::Status { state: State::Working, detail: None },
            ],
        })
    }

    fn map_message(&mut self, v: &Value) -> Vec<Event> {
        match v["type"].as_str().unwrap_or("") {
            "stream_event" => {
                let e = &v["event"];
                match e["type"].as_str().unwrap_or("") {
                    "message_start" => {
                        self.msg_id = s(&e["message"]["id"]);
                        self.active_text_id = None;
                        vec![]
                    }
                    "content_block_delta" => {
                        let base = format!("{}:{}", self.msg_id, e["index"]);
                        match e["delta"]["type"].as_str().unwrap_or("") {
                            "text_delta" => {
                                let id = self.active_text_id.get_or_insert_with(|| base.clone()).clone();
                                vec![Event::MessageDelta { id, role: Role::Assistant, text: s(&e["delta"]["text"]) }]
                            }
                            "thinking_delta" => {
                                vec![Event::MessageDelta { id: format!("{base}:thinking"), role: Role::Reasoning, text: s(&e["delta"]["thinking"]) }]
                            }
                            _ => vec![],
                        }
                    }
                    _ => vec![],
                }
            }
            "assistant" => {
                if let Some(model) = v["message"]["model"].as_str()
                    && let Some(&w) = self.model_windows.get(model)
                {
                    self.last_model_limit = Some(w);
                }
                let mid = s(&v["message"]["id"]);
                let Some(blocks) = v["message"]["content"].as_array() else { return vec![raw(v)] };
                let mut out: Vec<Event> = blocks
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| match b["type"].as_str().unwrap_or("") {
                        "text" => {
                            let id = self.active_text_id.take().unwrap_or_else(|| format!("{mid}:{i}"));
                            Some(Event::MessageFinal { id, role: Role::Assistant, text: s(&b["text"]) })
                        }
                        "thinking" => {
                            Some(Event::MessageFinal { id: format!("{mid}:{i}:thinking"), role: Role::Reasoning, text: s(&b["thinking"]) })
                        }
                        "tool_use" => Some(Event::ToolStarted { id: s(&b["id"]), name: s(&b["name"]), input: b["input"].clone() }),
                        _ => None,
                    })
                    .collect();
                if let Some(u) = usage_tokens(&v["message"]["usage"]) {
                    self.last_turn_usage = Some(u);
                    out.push(Event::ContextUsage {
                        used: u,
                        limit: self.last_model_limit.unwrap_or(0),
                    });
                }
                out
            }
            "user" => v["message"]["content"]
                .as_array()
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b["type"] == "tool_result")
                        .map(|b| Event::ToolFinished {
                            id: s(&b["tool_use_id"]),
                            status: if b["is_error"] == true { "error".into() } else { "completed".into() },
                            output: text_of(&b["content"]),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            "result" => {
                let is_error = v["is_error"] == true;
                let error = is_error.then(|| {
                    v["result"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| v["errors"].as_array().and_then(|a| a.first()).and_then(|e| e.as_str()))
                        .map(str::to_string)
                        .unwrap_or_else(|| s(&v["subtype"]))
                });
                let mut out = vec![Event::TurnFinished { ok: !is_error, error }];
                if let Some(usage_ev) = extract_claude_context_usage(v, self.last_turn_usage.take(), &self.model_windows) {
                    if let Event::ContextUsage { limit, .. } = &usage_ev
                        && *limit > 0
                    {
                        self.last_model_limit = Some(*limit);
                    }
                    out.push(usage_ev);
                }
                out.push(Event::Status { state: State::Idle, detail: None });
                out
            }
            _ => vec![raw(v)],
        }
    }
}

fn usage_tokens(u: &Value) -> Option<u64> {
    if !u.is_object() {
        return None;
    }
    let input = u["input_tokens"].as_u64().unwrap_or(0);
    let cache_read = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
    let cache_create = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
    let output = u["output_tokens"].as_u64().unwrap_or(0);
    let total = input + cache_read + cache_create + output;
    (total > 0).then_some(total)
}

fn extract_claude_context_usage(
    v: &Value,
    last_msg_used: Option<u64>,
    model_windows: &HashMap<String, u64>,
) -> Option<Event> {
    let used = last_msg_used.or_else(|| usage_tokens(&v["usage"]))?;
    let limit = v["modelUsage"]
        .as_object()
        .and_then(|m| {
            m.iter()
                .filter_map(|(model, entry)| {
                    model_windows
                        .get(model)
                        .copied()
                        .or_else(|| entry["contextWindow"].as_u64())
                })
                .filter(|&w| w > 0)
                .max()
        })
        .unwrap_or(200_000);
    Some(Event::ContextUsage { used, limit })
}

fn default_claude_json_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(std::path::PathBuf::from(home).join(".claude.json"))
}

fn load_claude_model_windows(path: &std::path::Path) -> HashMap<String, u64> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return HashMap::new();
    };
    let windows = v["cachedGrowthBookFeatures"]["tengu_glimmering_blanket"]["windows"]
        .as_object()
        .or_else(|| v["cachedFeatureFlags"]["tengu_glimmering_blanket"]["windows"].as_object());
    let Some(map) = windows else {
        return HashMap::new();
    };
    map.iter()
        .filter_map(|(k, val)| val.as_u64().filter(|&w| w > 0).map(|w| (k.clone(), w)))
        .collect()
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn control_response(id: &str, result: Value) -> Value {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": result } })
}

/// Perguntas do `input` de `AskUserQuestion`. `None` se faltar texto de pergunta, opcao ou rotulo (entrada ilegivel),
/// ou se dois textos de pergunta forem iguais (`answers` e indexado pelo texto: seria ambiguo).
/// Textos e rotulos sao devolvidos como vieram, sem aparar: a chave de `answers` precisa bater com a da CLI.
fn parse_questions(input: &Value) -> Option<Vec<Question>> {
    let arr = input["questions"].as_array().filter(|a| !a.is_empty())?;
    let questions: Vec<Question> = arr.iter().map(parse_question).collect::<Option<_>>()?;
    let mut textos: Vec<&str> = questions.iter().map(|q| q.question.as_str()).collect();
    textos.sort_unstable();
    let repetido = textos.windows(2).any(|par| par[0] == par[1]);
    (!repetido).then_some(questions)
}

fn parse_question(q: &Value) -> Option<Question> {
    let question = q["question"].as_str().filter(|t| !t.trim().is_empty())?.to_string();
    let options = q["options"].as_array().filter(|o| !o.is_empty())?.iter().map(parse_option).collect::<Option<Vec<_>>>()?;
    Some(Question { header: s(&q["header"]), question, options, multi_select: q["multiSelect"].as_bool().unwrap_or(false) })
}

fn parse_option(o: &Value) -> Option<QuestionOption> {
    let label = o["label"].as_str().filter(|t| !t.trim().is_empty())?.to_string();
    Some(QuestionOption { label, description: s(&o["description"]) })
}

fn raw(v: &Value) -> Event {
    Event::Raw { cli: CLI.into(), payload: v.clone() }
}

/// Resposta `control_response` ao `initialize` -> `commands_available`. `None` se a CLI recusou o initialize
/// (a sessao segue sem lista de comandos).
pub fn commands_event(v: &Value) -> Option<Event> {
    if v["response"]["subtype"] == "error" {
        return None;
    }
    Some(Event::CommandsAvailable { commands: Translator::commands_from_initialize(v) })
}

/// Descricao sem o sufixo de origem, e a origem que o sufixo indica (sem sufixo: `Cli`).
fn split_source(description: &str) -> (String, CommandSource) {
    for (suffix, source) in SOURCE_SUFFIXES {
        if let Some(rest) = description.strip_suffix(suffix) {
            return (rest.trim_end().to_string(), source);
        }
    }
    (description.trim_end().to_string(), CommandSource::Cli)
}

/// Texto de um `content` de tool_result (string ou lista de blocos de texto).
fn text_of(content: &Value) -> Option<String> {
    match content {
        Value::String(t) => Some(t.clone()),
        Value::Array(a) => {
            let t = a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
            (!t.is_empty()).then_some(t)
        }
        _ => None,
    }
}

/// Resposta automatica a uma linha do Claude quando o modo `allow_all` esta ativo.
/// `AskUserQuestion` nunca e auto-aprovado (depende da resposta do usuario). `None` = nao auto-aprovar.
/// Sem E/S: so decide e monta o payload. Checa `can_use_tool` antes de parsear o JSON.
pub fn auto_approve_reply(line: &str, allow_all: bool) -> Option<Value> {
    if !allow_all || !line.contains("can_use_tool") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let req = &v["request"];
    if v["type"] != "control_request" || req["subtype"] != "can_use_tool" || req["tool_name"].as_str() == Some("AskUserQuestion") {
        return None;
    }
    Some(json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": s(&v["request_id"]),
            "response": { "behavior": "allow", "updatedInput": req["input"] }
        }
    }))
}

/// Pedido `can_use_tool` -> `(ferramenta, detalhe)`. `None` = outro tipo de `control_request` (nao suportado).
pub fn map_permission_request(req: &Value) -> Option<(String, String)> {
    if req["subtype"] != "can_use_tool" {
        return None;
    }
    let tool = s(&req["tool_name"]);
    let input = &req["input"];
    let detail = ["command", "file_path", "path", "url", "pattern"]
        .iter()
        .find_map(|k| input[k].as_str())
        .map(str::to_string)
        .or_else(|| req["title"].as_str().map(str::to_string))
        .unwrap_or_else(|| input.to_string());
    Some((tool, detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deltas_usam_o_mesmo_id_do_texto_final() {
        let mut t = Translator::new();
        assert!(t
            .on_value(&json!({ "type": "stream_event", "event": { "type": "message_start", "message": { "id": "m1" } } }))
            .events
            .is_empty());
        let d = t.on_value(&json!({
            "type": "stream_event",
            "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "oi" } }
        }));
        let f = t.on_value(&json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "text", "text": "oi" }] } }));
        assert_eq!(d.events, vec![Event::MessageDelta { id: "m1:0".into(), role: Role::Assistant, text: "oi".into() }]);
        assert_eq!(f.events, vec![Event::MessageFinal { id: "m1:0".into(), role: Role::Assistant, text: "oi".into() }]);
    }

    #[test]
    fn thinking_e_text_com_mesmo_indice_nao_colidem_no_id() {
        let mut t = Translator::new();
        let th = t.on_value(&json!({
            "type": "assistant",
            "message": { "id": "m2", "content": [{ "type": "thinking", "thinking": "pensando" }] }
        }));
        let tx = t.on_value(&json!({
            "type": "assistant",
            "message": { "id": "m2", "content": [{ "type": "text", "text": "resposta" }] }
        }));
        assert_eq!(
            th.events,
            vec![Event::MessageFinal { id: "m2:0:thinking".into(), role: Role::Reasoning, text: "pensando".into() }]
        );
        assert_eq!(
            tx.events,
            vec![Event::MessageFinal { id: "m2:0".into(), role: Role::Assistant, text: "resposta".into() }]
        );
    }

    #[test]
    fn ferramenta_inicia_e_termina() {
        let mut t = Translator::new();
        let a = t.on_value(&json!({
            "type": "assistant",
            "message": { "id": "m", "content": [{ "type": "tool_use", "id": "tu1", "name": "Bash", "input": { "command": "ls" } }] }
        }));
        assert!(matches!(&a.events[0], Event::ToolStarted { id, name, .. } if id == "tu1" && name == "Bash"));
        let u = t.on_value(&json!({
            "type": "user",
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "tu1", "content": "a b", "is_error": false }] }
        }));
        assert_eq!(u.events, vec![Event::ToolFinished { id: "tu1".into(), status: "completed".into(), output: Some("a b".into()) }]);
    }

    #[test]
    fn resultado_com_erro() {
        let mut t = Translator::new();
        let r = t.on_value(&json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "result": "falhou" }));
        assert!(matches!(&r.events[0], Event::TurnFinished { ok: false, error: Some(e) } if e == "falhou"));
        assert_eq!(r.events[1], Event::Status { state: State::Idle, detail: None });
    }

    /// Tipo desconhecido ou formato inesperado vira Raw/vazio, sem panico.
    #[test]
    fn desconhecido_nao_derruba() {
        let mut t = Translator::new();
        assert!(matches!(&t.on_value(&json!({ "type": "tipo_novo" })).events[0], Event::Raw { .. }));
        assert!(matches!(&t.on_value(&json!({ "type": "assistant", "message": 42 })).events[0], Event::Raw { .. }));
        assert_eq!(t.on_value(&Value::Null).events.len(), 1);
        assert!(matches!(&t.on_line("nao e json").events[0], Event::Raw { .. }));
    }

    #[test]
    fn pedido_de_permissao_e_resposta_para_cada_decisao() {
        let mut t = Translator::new();
        let out = t.on_value(&json!({
            "type": "control_request",
            "request_id": "r1",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "rm x" } }
        }));
        assert!(out.reply.is_none());
        assert!(matches!(&out.events[0], Event::PermissionRequested { id, tool, detail, .. } if id == "r1" && tool == "Bash" && detail == "rm x"));
        assert_eq!(out.events[1], Event::Status { state: State::WaitingPermission, detail: None });

        let reply = t.respond_permission("r1", Decision::Approve).unwrap();
        assert_eq!(reply.payload["response"]["response"]["behavior"], "allow");
        assert_eq!(reply.events[0], Event::PermissionResolved { id: "r1".into(), decision: "approve".into() });
        // Segunda resposta ao mesmo pedido e erro de estado.
        assert!(matches!(t.respond_permission("r1", Decision::Deny), Err(Error::State(_))));
    }

    #[test]
    fn control_request_nao_suportado_devolve_erro_e_cancelamento_limpa_pedido() {
        let mut t = Translator::new();
        let out = t.on_value(&json!({ "type": "control_request", "request_id": "r2", "request": { "subtype": "hook_callback" } }));
        assert!(matches!(&out.events[0], Event::Raw { .. }));
        assert_eq!(out.reply.unwrap()["response"]["subtype"], "error");

        t.on_value(&json!({
            "type": "control_request",
            "request_id": "r3",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" } }
        }));
        let cancelled = t.on_value(&json!({ "type": "control_cancel_request", "request_id": "r3" }));
        assert_eq!(cancelled.events, vec![Event::PermissionResolved { id: "r3".into(), decision: "cancelled".into() }]);
        assert!(matches!(t.respond_permission("r3", Decision::Approve), Err(Error::State(_))));
    }

    #[test]
    fn extrai_modelos_do_initialize_ordenando_primarios_e_respeitando_supports_effort() {
        let resp = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "probe-1",
                "response": {
                    "models": [
                        {
                            "value": "claude-haiku-4-5-20251001",
                            "displayName": "Haiku 4.5",
                            "overflow": true,
                            "supportsThinkingOff": true
                        },
                        {
                            "value": "default",
                            "displayName": "Sonnet 5.5",
                            "supportsEffort": true,
                            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"]
                        },
                        {
                            "value": "fable",
                            "displayName": "Fable 5.2",
                            "supportsEffort": true,
                            "supportedEffortLevels": ["low", "medium", "high"]
                        }
                    ]
                }
            }
        });
        let models = Translator::models_from_initialize(&resp).unwrap();
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "default");
        assert!(models[0].default);
        assert_eq!(models[0].name, "Sonnet 5.5");
        assert_eq!(models[0].efforts, vec!["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(models[1].id, "fable");
        assert_eq!(models[2].id, "claude-haiku-4-5-20251001");
        assert!(models[2].efforts.is_empty());
    }

    use QuestionRespondOutcome::{Answered, Dismissed};

    fn resp(selected: &[u32], other: Option<&str>) -> QuestionAnswer {
        QuestionAnswer { selected: selected.to_vec(), other: other.map(str::to_string) }
    }

    fn ask_line(id: &str, input: Value) -> Value {
        json!({ "type": "control_request", "request_id": id, "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": input } })
    }

    /// Q1: seleção única (2 opções). Q2: múltipla (3 opções, com descrição numa delas).
    fn input_duas_perguntas() -> Value {
        json!({
            "questions": [
                { "header": "Cor", "question": "Qual cor?", "multiSelect": false, "options": [{ "label": "Azul", "description": "do céu" }, { "label": "Verde" }] },
                { "header": "Itens", "question": "Quais itens?", "multiSelect": true, "options": [{ "label": "A" }, { "label": "B" }, { "label": "C" }] }
            ]
        })
    }

    /// AskUserQuestion vira `question_requested` e nunca `permission_requested`; o evento não carrega JSON bruto.
    #[test]
    fn ask_user_question_vira_pergunta_e_nunca_permissao() {
        let mut t = Translator::new();
        let out = t.on_value(&ask_line("req-q", input_duas_perguntas()));
        assert!(out.reply.is_none());
        assert!(!out.events.iter().any(|e| matches!(e, Event::PermissionRequested { .. })), "{:?}", out.events);
        let Event::QuestionRequested { id, questions } = &out.events[0] else { panic!("{:?}", out.events) };
        assert_eq!(id, "req-q");
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].header, "Cor");
        assert_eq!(questions[0].options[0].description, "do céu");
        assert!(questions[1].multi_select);
        assert_eq!(out.events[1], Event::Status { state: State::WaitingPermission, detail: None });
        let serializado = serde_json::to_string(&out.events).unwrap();
        for bruto in ["tool_name", "request_id", "multiSelect", "AskUserQuestion"] {
            assert!(!serializado.contains(bruto), "JSON bruto vazou ({bruto}): {serializado}");
        }
    }

    /// Entrada ilegível (sem pergunta, sem opção, sem texto, não objeto): nega sozinho e emite raw.
    #[test]
    fn entrada_ilegivel_e_negada_sozinha_com_raw() {
        let mut t = Translator::new();
        let entradas = [
            json!({ "questions": [] }),
            json!({ "questions": [{ "question": "Q?", "options": [] }] }),
            json!({ "questions": [{ "options": [{ "label": "A" }] }] }),
            json!({ "questions": [{ "question": "Q?", "options": [{ "label": "" }] }] }),
            json!("nada"),
        ];
        for input in entradas {
            let out = t.on_value(&ask_line("req-x", input));
            assert_eq!(out.events.len(), 1, "{:?}", out.events);
            assert!(matches!(&out.events[0], Event::Raw { .. }));
            let reply = out.reply.expect("deve responder deny");
            assert_eq!(reply["response"]["request_id"], "req-x");
            assert_eq!(reply["response"]["response"]["behavior"], "deny");
            assert!(matches!(t.respond_question("req-x", Answered, &[]), Err(Error::State(_))));
        }
    }

    /// Dois textos iguais são ambíguos: `answers` é indexado pelo texto. Nega sozinho e emite raw.
    #[test]
    fn texto_de_pergunta_repetido_e_ilegivel() {
        let mut t = Translator::new();
        let pergunta = |texto: &str| json!({ "question": texto, "options": [{ "label": "A" }] });
        let input = json!({ "questions": [pergunta("Confirmar?"), pergunta("Confirmar?")] });
        let out = t.on_value(&ask_line("req-dup", input));
        assert_eq!(out.events.len(), 1, "{:?}", out.events);
        assert!(matches!(&out.events[0], Event::Raw { .. }), "{:?}", out.events);
        let reply = out.reply.expect("deve responder deny");
        assert_eq!(reply["response"]["response"]["behavior"], "deny");
        assert!(matches!(t.respond_question("req-dup", Answered, &[]), Err(Error::State(_))));
    }

    /// Respostas inválidas nunca viram `allow`; a pergunta segue pendente e aceita resposta válida depois.
    #[test]
    fn resposta_invalida_nao_aprova_e_pergunta_segue_pendente() {
        let mut t = Translator::new();
        t.on_value(&ask_line("req-q", input_duas_perguntas()));
        let ruins = [
            vec![resp(&[0], None)],                       // quantidade errada
            vec![resp(&[5], None), resp(&[0], None)],     // índice fora de options
            vec![resp(&[0], Some("x")), resp(&[0], None)], // seleção única com duas escolhas
            vec![resp(&[], None), resp(&[0], None)],      // sem escolha
            vec![resp(&[0], None), resp(&[], Some("  "))], // "Outro" só com espaços
            vec![resp(&[0], None), resp(&[1, 1], None)],  // índice repetido
        ];
        for respostas in ruins {
            let r = t.respond_question("req-q", Answered, &respostas);
            assert!(matches!(r, Err(Error::InvalidAnswer(_))), "{respostas:?}: {r:?}");
        }
        let ok = t.respond_question("req-q", Answered, &[resp(&[1], None), resp(&[0, 2], Some(" Extra "))]).unwrap();
        assert_eq!(ok.payload["response"]["response"]["behavior"], "allow");
        assert_eq!(ok.payload["response"]["response"]["updatedInput"]["answers"]["Qual cor?"], "Verde");
        assert_eq!(ok.payload["response"]["response"]["updatedInput"]["answers"]["Quais itens?"], "A, C, Extra");
        assert_eq!(ok.events[0], Event::QuestionResolved { id: "req-q".into(), outcome: QuestionOutcome::Answered });
        // Segunda resposta ao mesmo pedido: erro de estado (vira -32004 no daemon).
        assert!(matches!(t.respond_question("req-q", Answered, &[resp(&[0], None), resp(&[0], None)]), Err(Error::State(_))));
    }

    /// `permission.respond` nunca responde pergunta, nem com `approve`; a pergunta segue pendente.
    #[test]
    fn respond_permission_nunca_responde_pergunta() {
        let mut t = Translator::new();
        t.on_value(&ask_line("req-q", input_duas_perguntas()));
        for d in [Decision::Approve, Decision::ApproveForSession, Decision::Deny, Decision::Cancel] {
            assert!(matches!(t.respond_permission("req-q", d), Err(Error::State(_))), "{d:?}");
        }
        assert!(t.respond_question("req-q", Answered, &[resp(&[0], None), resp(&[0], None)]).is_ok());
    }

    /// Cancelamento pela CLI resolve a pergunta; depois disso ela não aceita resposta.
    #[test]
    fn cancelamento_pela_cli_resolve_a_pergunta() {
        let mut t = Translator::new();
        t.on_value(&ask_line("req-q", input_duas_perguntas()));
        let c = t.on_value(&json!({ "type": "control_cancel_request", "request_id": "req-q" }));
        assert_eq!(c.events, vec![Event::QuestionResolved { id: "req-q".into(), outcome: QuestionOutcome::Cancelled }]);
        assert!(matches!(t.respond_question("req-q", Answered, &[resp(&[0], None), resp(&[0], None)]), Err(Error::State(_))));
    }

    /// Recusa: nega com mensagem, sem `updatedInput`; com respostas é erro e a pergunta segue pendente.
    #[test]
    fn recusa_nega_e_resolve_como_dismissed() {
        let mut t = Translator::new();
        t.on_value(&ask_line("req-q", input_duas_perguntas()));
        assert!(matches!(t.respond_question("req-q", Dismissed, &[resp(&[0], None), resp(&[0], None)]), Err(Error::InvalidAnswer(_))));
        let ok = t.respond_question("req-q", Dismissed, &[]).unwrap();
        assert_eq!(ok.payload["response"]["response"]["behavior"], "deny");
        assert!(ok.payload["response"]["response"].get("updatedInput").is_none());
        assert_eq!(ok.events[0], Event::QuestionResolved { id: "req-q".into(), outcome: QuestionOutcome::Dismissed });
    }

    fn can_use_tool_line(tool: &str) -> String {
        json!({
            "type": "control_request",
            "request_id": "auto-1",
            "request": { "subtype": "can_use_tool", "tool_name": tool, "input": { "command": "ls" } }
        })
        .to_string()
    }

    #[test]
    fn auto_aprova_ferramenta_em_allow_all() {
        let reply = auto_approve_reply(&can_use_tool_line("Bash"), true).expect("deve auto-aprovar");
        assert_eq!(reply["type"], "control_response");
        assert_eq!(reply["response"]["subtype"], "success");
        assert_eq!(reply["response"]["request_id"], "auto-1");
        assert_eq!(reply["response"]["response"]["behavior"], "allow");
        assert_eq!(reply["response"]["response"]["updatedInput"]["command"], "ls");
    }

    #[test]
    fn allow_all_nao_auto_aprova_ask_user_question() {
        assert!(auto_approve_reply(&can_use_tool_line("AskUserQuestion"), true).is_none());
    }

    #[test]
    fn modo_ask_nao_auto_aprova() {
        assert!(auto_approve_reply(&can_use_tool_line("Bash"), false).is_none());
    }

    #[test]
    fn auto_aprovacao_ignora_linhas_que_nao_sao_pedido_de_permissao() {
        assert!(auto_approve_reply(r#"{"type":"assistant","message":{"content":"can_use_tool"}}"#, true).is_none());
        assert!(auto_approve_reply("nao e json can_use_tool", true).is_none());
        let outro = json!({ "type": "control_request", "request_id": "x", "request": { "subtype": "hook_callback" } });
        assert!(auto_approve_reply(&outro.to_string(), true).is_none());
    }

    #[test]
    fn texto_final_reaproveita_id_do_delta_mesmo_com_indice_diferente() {
        let mut t = Translator::new();
        t.on_value(&json!({ "type": "stream_event", "event": { "type": "message_start", "message": { "id": "m9" } } }));
        let d = t.on_value(&json!({
            "type": "stream_event",
            "event": { "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "ola" } }
        }));
        let f = t.on_value(&json!({ "type": "assistant", "message": { "id": "m9", "content": [{ "type": "text", "text": "ola" }] } }));
        assert_eq!(d.events[0], Event::MessageDelta { id: "m9:1".into(), role: Role::Assistant, text: "ola".into() });
        assert_eq!(f.events[0], Event::MessageFinal { id: "m9:1".into(), role: Role::Assistant, text: "ola".into() });
    }

    /// Resposta sintetica ao `initialize` de sessao (formato em `response.response.commands`).
    fn init_com_comandos(commands: Value) -> Value {
        json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": COMMANDS_INIT_ID, "response": { "commands": commands } }
        })
    }

    #[test]
    fn comandos_do_initialize_com_e_sem_sufixo_de_origem() {
        let v = init_com_comandos(json!([
            { "name": "compact", "description": "Compacta a conversa", "argumentHint": "" },
            { "name": "review", "description": "Revisa o codigo (project)", "argumentHint": "<arquivo>" },
            { "name": "meu", "description": "Meu comando (user)", "argumentHint": "" },
            { "name": "sync", "description": "Sincronizado (claude.ai sync)" },
            { "description": "sem nome, ignorado" }
        ]));
        let mut t = Translator::new();
        let out = t.on_value(&v);
        assert_eq!(out.reply, None);
        let Event::CommandsAvailable { commands } = &out.events[0] else { panic!("{:?}", out.events) };
        assert_eq!(
            commands,
            &vec![
                CommandInfo { name: "compact".into(), description: "Compacta a conversa".into(), hint: None, source: CommandSource::Cli },
                CommandInfo {
                    name: "review".into(),
                    description: "Revisa o codigo".into(),
                    hint: Some("<arquivo>".into()),
                    source: CommandSource::Project,
                },
                CommandInfo { name: "meu".into(), description: "Meu comando".into(), hint: None, source: CommandSource::Global },
                CommandInfo { name: "sync".into(), description: "Sincronizado".into(), hint: None, source: CommandSource::Global },
            ]
        );
        assert_eq!(out.events.len(), 1);
    }

    /// `initialize` recusado nao emite lista (a sessao segue sem comandos, sem erro).
    #[test]
    fn initialize_com_erro_nao_emite_comandos() {
        let v = json!({ "type": "control_response", "response": { "subtype": "error", "request_id": COMMANDS_INIT_ID, "error": "nao suportado" } });
        assert!(Translator::new().on_value(&v).events.is_empty());
    }

    /// Sem o campo `commands` a CLI nao tem comandos: lista vazia (o menu fica sem itens da CLI).
    #[test]
    fn initialize_sem_campo_commands_emite_lista_vazia() {
        let v = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": COMMANDS_INIT_ID, "response": {} } });
        assert_eq!(Translator::new().on_value(&v).events, vec![Event::CommandsAvailable { commands: vec![] }]);
    }

    /// Outro `control_response` (ex.: resposta a `set_model`) nao vira lista de comandos.
    #[test]
    fn outra_resposta_de_controle_nao_emite_comandos() {
        let v = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "req-1", "response": {} } });
        assert!(!Translator::new().on_value(&v).events.iter().any(|e| matches!(e, Event::CommandsAvailable { .. })));
    }

    #[test]
    fn contexto_usa_ultima_mensagem_assistant_em_vez_da_soma_cumulativa_do_result() {
        let mut t = Translator::new();
        t.on_value(&json!({
            "type": "assistant",
            "message": {
                "id": "m1",
                "content": [{ "type": "text", "text": "ok" }],
                "usage": { "input_tokens": 10_000, "cache_read_input_tokens": 70_000, "output_tokens": 500 }
            }
        }));
        let out = t.on_value(&json!({
            "type": "result",
            "is_error": false,
            "usage": { "input_tokens": 50_000, "cache_read_input_tokens": 250_000, "output_tokens": 2_000 },
            "modelUsage": {
                "claude-haiku-4-5": { "contextWindow": 200_000 },
                "claude-sonnet-4-5[1m]": { "contextWindow": 1_000_000 }
            }
        }));
        assert!(out.events.contains(&Event::ContextUsage { used: 80_500, limit: 1_000_000 }));
    }

    #[test]
    fn contexto_respeita_janela_configurada_no_claude_json() {
        let mut windows = HashMap::new();
        windows.insert("claude-haiku-5-5".to_string(), 400_000);
        let mut t = Translator::with_model_windows(windows);
        let first = t.on_value(&json!({
            "type": "assistant",
            "message": {
                "id": "m1",
                "model": "claude-haiku-5-5",
                "content": [{ "type": "text", "text": "ok" }],
                "usage": { "input_tokens": 20_000, "cache_read_input_tokens": 40_000, "output_tokens": 0 }
            }
        }));
        assert!(first.events.contains(&Event::ContextUsage { used: 60_000, limit: 400_000 }));

        let res = t.on_value(&json!({
            "type": "result",
            "is_error": false,
            "modelUsage": { "claude-haiku-5-5": { "contextWindow": 1_000_000 } }
        }));
        assert!(res.events.contains(&Event::ContextUsage { used: 60_000, limit: 400_000 }));
    }
}
