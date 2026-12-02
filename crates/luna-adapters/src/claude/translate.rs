//! Tradutor do stream-json do Claude Code -> eventos do Luna, sem E/S.
//!
//! Protocolo lido em `sdk.d.ts` do pacote `@anthropic-ai/claude-agent-sdk` 0.3.333
//! (so leitura; nada foi copiado). Permissoes via `control_request` (`can_use_tool`) ->
//! `control_response`.

use crate::{Error, Result};
use luna_protocol::{api::ModelInfo, Decision, Event, Role, State};
use serde_json::{json, Value};
use std::collections::HashMap;

const CLI: &str = "claude";

struct PendingPerm {
    tool: String,
    input: Value,
    suggestions: Value,
}

/// Resultado de processar uma linha JSON vinda do stdout do Claude.
#[derive(Debug, PartialEq)]
pub struct LineOutcome {
    pub events: Vec<Event>,
    /// Resposta que o adaptador deve enviar de volta (ex.: erro para `control_request` nao suportado).
    pub reply: Option<Value>,
}

/// Resposta a enviar ao Claude depois de uma decisao do usuario.
#[derive(Debug, PartialEq)]
pub struct PermissionReply {
    pub payload: Value,
    pub events: Vec<Event>,
}

#[derive(Default)]
pub struct Translator {
    msg_id: String,
    active_text_id: Option<String>,
    perms: HashMap<String, PendingPerm>,
}

impl Translator {
    pub fn new() -> Self {
        Self::default()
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
                } else {
                    vec![]
                };
                LineOutcome { events, reply: None }
            }
            _ => LineOutcome { events: self.map_message(v), reply: None },
        }
    }

    fn on_control_request(&mut self, v: &Value) -> LineOutcome {
        let id = v["request_id"].as_str().unwrap_or_default().to_string();
        let req = &v["request"];
        match map_permission_request(req) {
            Some((tool, detail)) => {
                self.perms.insert(
                    id.clone(),
                    PendingPerm {
                        tool: tool.clone(),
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

    /// Decisao do usuario sobre um pedido de permissao pendente.
    pub fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<PermissionReply> {
        self.respond_permission_with_answers(id, decision, None)
    }

    /// Decisao do usuario sobre um pedido de permissao ou `AskUserQuestion` com respostas.
    pub fn respond_permission_with_answers(
        &mut self,
        id: &str,
        decision: Decision,
        answers: Option<Value>,
    ) -> Result<PermissionReply> {
        let pending = self
            .perms
            .get(id)
            .ok_or_else(|| Error::State(format!("pedido de permissao desconhecido: {id}")))?;
        // AskUserQuestion so e aprovado com respostas; sem elas o pedido segue pendente.
        if pending.tool == "AskUserQuestion"
            && matches!(decision, Decision::Approve | Decision::ApproveForSession)
            && !answers.as_ref().and_then(Value::as_object).is_some_and(|o| !o.is_empty())
        {
            return Err(Error::Unsupported("AskUserQuestion exige respostas (answers) para ser aprovado".into()));
        }
        let p = self
            .perms
            .remove(id)
            .ok_or_else(|| Error::State(format!("pedido de permissao desconhecido: {id}")))?;
        let mut updated_input = p.input;
        // So AskUserQuestion recebe respostas; nas demais ferramentas `answers` e ignorado.
        if let Some(ans) = answers
            && p.tool == "AskUserQuestion"
            && let Some(obj) = updated_input.as_object_mut()
        {
            obj.insert("answers".into(), ans);
        }
        let result = match decision {
            Decision::Approve => json!({ "behavior": "allow", "updatedInput": updated_input }),
            Decision::ApproveForSession => {
                json!({ "behavior": "allow", "updatedInput": updated_input, "updatedPermissions": p.suggestions })
            }
            Decision::Deny => json!({ "behavior": "deny", "message": "Negado pelo usuario no Luna" }),
            Decision::Cancel => json!({ "behavior": "deny", "message": "Cancelado pelo usuario no Luna", "interrupt": true }),
        };
        Ok(PermissionReply {
            payload: json!({
                "type": "control_response",
                "response": { "subtype": "success", "request_id": id, "response": result }
            }),
            events: vec![
                Event::PermissionResolved { id: id.into(), decision: decision.as_str().into() },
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
                let mid = s(&v["message"]["id"]);
                let Some(blocks) = v["message"]["content"].as_array() else { return vec![raw(v)] };
                blocks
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
                    .collect()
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
                if let Some(usage_ev) = extract_claude_context_usage(v) {
                    out.push(usage_ev);
                }
                out.push(Event::Status { state: State::Idle, detail: None });
                out
            }
            _ => vec![raw(v)],
        }
    }
}

fn extract_claude_context_usage(v: &Value) -> Option<Event> {
    let u = v.get("usage")?;
    let input = u["input_tokens"].as_u64().unwrap_or(0);
    let cache_read = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
    let cache_create = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
    let output = u["output_tokens"].as_u64().unwrap_or(0);
    let used = input + cache_read + cache_create + output;
    if used == 0 {
        return None;
    }
    let limit = v["modelUsage"]
        .as_object()
        .and_then(|m| m.values().find_map(|entry| entry["contextWindow"].as_u64()))
        .filter(|&w| w > 0)
        .unwrap_or(200_000);
    Some(Event::ContextUsage { used, limit })
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn raw(v: &Value) -> Event {
    Event::Raw { cli: CLI.into(), payload: v.clone() }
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
    if tool == "AskUserQuestion" {
        return Some((tool, input.to_string()));
    }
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

    #[test]
    fn ask_user_question_preserva_json_e_injeta_answers() {
        let mut t = Translator::new();
        let out = t.on_value(&json!({
            "type": "control_request",
            "request_id": "req-q",
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [{ "question": "Qual cor?", "options": [{ "label": "Azul" }] }]
                }
            }
        }));
        assert!(matches!(&out.events[0], Event::PermissionRequested { tool, detail, .. } if tool == "AskUserQuestion" && detail.contains("Qual cor?")));
        let reply = t
            .respond_permission_with_answers("req-q", Decision::Approve, Some(json!({ "Qual cor?": "Azul" })))
            .unwrap();
        assert_eq!(reply.payload["response"]["response"]["behavior"], "allow");
        assert_eq!(reply.payload["response"]["response"]["updatedInput"]["answers"]["Qual cor?"], "Azul");
    }

    /// AskUserQuestion nunca e aprovado sem respostas; o pedido continua pendente para nova resposta.
    #[test]
    fn ask_user_question_nao_aprova_sem_respostas() {
        let mut t = Translator::new();
        for id in ["req-a", "req-b", "req-c"] {
            t.on_value(&json!({
                "type": "control_request",
                "request_id": id,
                "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": { "questions": [] } }
            }));
        }
        assert!(matches!(t.respond_permission_with_answers("req-a", Decision::Approve, None), Err(Error::Unsupported(_))));
        assert!(t.respond_permission_with_answers("req-a", Decision::Approve, Some(json!({}))).is_err());
        assert!(t.respond_permission_with_answers("req-b", Decision::ApproveForSession, None).is_err());
        // Negar nao exige respostas.
        assert!(t.respond_permission_with_answers("req-c", Decision::Deny, None).is_ok());
        // O pedido rejeitado continua pendente e aceita resposta valida depois.
        let ok = t.respond_permission_with_answers("req-a", Decision::Approve, Some(json!({ "Q?": "A" }))).unwrap();
        assert_eq!(ok.payload["response"]["response"]["updatedInput"]["answers"]["Q?"], "A");
    }

    /// `answers` so entra no `updatedInput` de AskUserQuestion; em outra ferramenta e ignorado.
    #[test]
    fn answers_nao_entram_no_input_de_outra_ferramenta() {
        let mut t = Translator::new();
        t.on_value(&json!({
            "type": "control_request",
            "request_id": "req-bash",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" } }
        }));
        let reply = t.respond_permission_with_answers("req-bash", Decision::Approve, Some(json!({ "Q?": "A" }))).unwrap();
        let input = &reply.payload["response"]["response"]["updatedInput"];
        assert_eq!(input["command"], "ls");
        assert!(input.get("answers").is_none(), "answers vazou para Bash: {input}");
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
}
