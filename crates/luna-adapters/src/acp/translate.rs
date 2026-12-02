//! Tradutor ACP -> eventos do Luna, sem E/S. Recebe mensagens JSON-RPC ja separadas e devolve eventos
//! (e, quando preciso, a resposta que deve ser enviada a CLI). Por nao ter E/S, uma sessao gravada
//! pode ser reproduzida inteira em teste (ver `tests/acp_replay.rs`).
//!
//! Esquema ACP v1 lido em `@agentclientprotocol/sdk` 2.12.0. O ACP nao tem "mensagem final": o texto
//! final e montado ao fim do turno a partir dos chunks.

use crate::{Error, Result};
use luna_protocol::{api::ModelInfo, CommandInfo, CommandSource, Decision, Event, Role, State};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Opcoes de decisao que o ACP oferece, por tipo (`kind`).
const ALLOW_ONCE: &str = "allow_once";
const ALLOW_ALWAYS: &str = "allow_always";
const REJECT_ONCE: &str = "reject_once";
const REJECT_ALWAYS: &str = "reject_always";

/// Codigo JSON-RPC de "metodo nao encontrado".
const METHOD_NOT_FOUND: i64 = -32601;

struct PendingPermission {
    /// Id JSON-RPC do pedido, para responder a ele.
    request_id: Value,
    /// (optionId, kind) como veio no pedido.
    options: Vec<(String, String)>,
}

/// Resposta que o adaptador deve enviar a CLI depois de uma decisao do usuario.
#[derive(Debug, PartialEq)]
pub struct PermissionReply {
    pub request_id: Value,
    /// Corpo `result` do JSON-RPC.
    pub result: Value,
    /// A decisao foi "cancelar": alem de responder, o turno deve ser interrompido.
    pub cancel_turn: bool,
    pub events: Vec<Event>,
}

/// Resultado de tratar um pedido vindo da CLI.
#[derive(Debug, PartialEq)]
pub struct RequestOutcome {
    pub events: Vec<Event>,
    /// Quando o pedido nao e suportado: `(codigo, mensagem)` do erro a devolver, para a CLI nao travar.
    pub error_reply: Option<(i64, &'static str)>,
}

pub struct Translator {
    cli: String,
    turn: u64,
    assistant: String,
    reasoning: String,
    permissions: HashMap<String, PendingPermission>,
}

impl Translator {
    pub fn new(cli: &str) -> Self {
        Self { cli: cli.to_string(), turn: 0, assistant: String::new(), reasoning: String::new(), permissions: HashMap::new() }
    }

    /// O usuario enviou um prompt: comeca um turno.
    pub fn begin_turn(&mut self) -> Vec<Event> {
        self.turn += 1;
        vec![Event::Status { state: State::Working, detail: None }]
    }

    /// Notificacao da CLI. `session/update` vira eventos; o resto vira `Raw`.
    pub fn on_notification(&mut self, method: &str, params: &Value) -> Vec<Event> {
        if method != "session/update" {
            return vec![self.raw(json!({ "method": method, "params": params }))];
        }
        let events = map_update(&self.cli, &params["update"], self.turn);
        for ev in &events {
            if let Event::MessageDelta { role, text, .. } = ev {
                match role {
                    Role::Reasoning => self.reasoning.push_str(text),
                    _ => self.assistant.push_str(text),
                }
            }
        }
        events
    }

    /// Pedido da CLI (ela espera resposta). So `session/request_permission` e suportado.
    pub fn on_request(&mut self, id: &Value, method: &str, params: &Value) -> RequestOutcome {
        if method != "session/request_permission" {
            return RequestOutcome {
                events: vec![self.raw(json!({ "unsupported_request": method, "params": params }))],
                error_reply: Some((METHOD_NOT_FOUND, "nao suportado pelo Luna")),
            };
        }
        let key = luna_protocol::jsonrpc::id_key(id);
        let options = params["options"]
            .as_array()
            .map(|a| a.iter().map(|o| (text(&o["optionId"]), text(&o["kind"]))).collect())
            .unwrap_or_default();
        let (tool, detail) = permission_summary(&params["toolCall"]);
        self.permissions.insert(key.clone(), PendingPermission { request_id: id.clone(), options });
        RequestOutcome {
            events: vec![
                Event::PermissionRequested {
                    id: key,
                    tool,
                    detail,
                    options: ["approve", "approve_session", "deny", "cancel"].map(String::from).to_vec(),
                },
                Event::Status { state: State::WaitingPermission, detail: None },
            ],
            error_reply: None,
        }
    }

    /// Requisicao para aplicar o modelo `wanted` a partir do `result` de `session/new`.
    /// `None` se ja e o atual; `Err` se a CLI nao oferece o modelo. Opcoes planas ou agrupadas (`group`).
    pub fn model_request(session_new_result: &Value, session_id: &str, wanted: &str) -> Result<Option<(&'static str, Value)>> {
        config_request(session_new_result, session_id, "model", "modelo", wanted)
    }

    /// Como `model_request`, para o nivel de raciocinio (`configOptions` com `category == "thought_level"`).
    pub fn effort_request(session_new_result: &Value, session_id: &str, wanted: &str) -> Result<Option<(&'static str, Value)>> {
        config_request(session_new_result, session_id, "thought_level", "effort", wanted)
    }

    /// Extrai a lista de modelos de `configOptions` da resposta de `session/new` (ignora o bloco
    /// legado `models`). Repete os niveis de `thought_level` em `efforts` de cada modelo.
    pub fn models_from_session_new(session_new_result: &Value) -> Result<Vec<ModelInfo>> {
        let opts = session_new_result["configOptions"]
            .as_array()
            .ok_or_else(|| Error::Protocol(format!("session/new sem configOptions: {session_new_result}")))?;
        let model_opt = opts
            .iter()
            .find(|o| o["category"] == "model" || o["id"] == "model")
            .ok_or_else(|| Error::Protocol("configOptions sem categoria 'model'".into()))?;
        let current = model_opt["currentValue"].as_str();
        let efforts: Vec<String> = opts
            .iter()
            .find(|o| o["category"] == "thought_level" || o["id"] == "thought_level")
            .map(|o| flatten_options(o).into_iter().map(|(id, _)| id).collect())
            .unwrap_or_default();
        let models = flatten_options(model_opt)
            .into_iter()
            .map(|(id, name)| ModelInfo { default: current == Some(id.as_str()), id, name, efforts: efforts.clone() })
            .collect();
        Ok(models)
    }

    /// Requisicao para aplicar `permission_mode` (`"ask"` -> `"default"`, `"allow_all"` -> `"auto"`)
    /// quando a CLI ACP anuncia `configOptions` com `category == "mode"` e o valor correspondente.
    pub fn mode_request(session_new_result: &Value, session_id: &str, permission_mode: &str) -> Result<Option<(&'static str, Value)>> {
        let wanted = match permission_mode {
            "ask" => "default",
            "allow_all" => "auto",
            other => return Err(Error::Unsupported(format!("modo de permissao invalido: {other}"))),
        };
        let Some(opt) = session_new_result["configOptions"]
            .as_array()
            .and_then(|a| a.iter().find(|o| o["category"] == "mode" || o["id"] == "mode"))
        else {
            return Ok(None);
        };
        if !flatten_options(opt).iter().any(|(id, _)| id == wanted) {
            return Ok(None);
        }
        config_request(session_new_result, session_id, "mode", "modo", wanted)
    }

    /// Decisao do usuario sobre um pedido pendente. So consome o pedido se a decisao for aplicavel.
    pub fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<PermissionReply> {
        let pending = self.permissions.get(id).ok_or_else(|| Error::State(format!("pedido de permissao desconhecido: {id}")))?;
        let pick = |kinds: &[&str]| -> Option<String> {
            kinds.iter().find_map(|k| pending.options.iter().find(|(_, kind)| kind == k).map(|(oid, _)| oid.clone()))
        };
        let chosen = match decision {
            Decision::Approve => pick(&[ALLOW_ONCE, ALLOW_ALWAYS]),
            Decision::ApproveForSession => pick(&[ALLOW_ALWAYS, ALLOW_ONCE]),
            Decision::Deny => pick(&[REJECT_ONCE, REJECT_ALWAYS]),
            Decision::Cancel => None,
        };
        let result = match chosen {
            Some(option_id) => json!({ "outcome": { "outcome": "selected", "optionId": option_id } }),
            None if decision == Decision::Cancel => json!({ "outcome": { "outcome": "cancelled" } }),
            None => {
                return Err(Error::Unsupported(format!(
                    "a CLI nao ofereceu uma opcao compativel com {decision:?} (opcoes: {:?})",
                    pending.options
                )))
            }
        };
        let request_id = pending.request_id.clone();
        self.permissions.remove(id);
        Ok(PermissionReply {
            request_id,
            result,
            cancel_turn: decision == Decision::Cancel,
            events: vec![
                Event::PermissionResolved { id: id.to_string(), decision: decision.as_str().to_string() },
                Event::Status { state: State::Working, detail: None },
            ],
        })
    }

    /// A CLI respondeu ao `session/prompt` (ou falhou): fecha o turno. Primeiro entrega o texto
    /// final montado dos chunks, depois `TurnFinished` e `Idle`.
    pub fn finish_turn(&mut self, response: std::result::Result<Value, String>) -> Vec<Event> {
        let mut events = vec![];
        let reasoning = std::mem::take(&mut self.reasoning);
        let assistant = std::mem::take(&mut self.assistant);
        if !reasoning.is_empty() {
            events.push(Event::MessageFinal { id: format!("t{}", self.turn), role: Role::Reasoning, text: reasoning });
        }
        if !assistant.is_empty() {
            events.push(Event::MessageFinal { id: format!("a{}", self.turn), role: Role::Assistant, text: assistant });
        }
        let (ok, error) = match response {
            Ok(v) => match v["stopReason"].as_str().unwrap_or("") {
                "end_turn" | "max_tokens" | "max_turn_requests" => (true, None),
                other => (false, Some(other.to_string())),
            },
            Err(e) => (false, Some(e)),
        };
        events.push(Event::TurnFinished { ok, error });
        events.push(Event::Status { state: State::Idle, detail: None });
        events
    }

    fn raw(&self, payload: Value) -> Event {
        Event::Raw { cli: self.cli.clone(), payload }
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// Texto dos blocos `content` de um tool_call (`{type:"content", content:{type:"text", text}}`).
fn tool_text(content: &Value) -> Option<String> {
    let t = content.as_array()?.iter().filter_map(|c| c["content"]["text"].as_str()).collect::<Vec<_>>().join("\n");
    (!t.is_empty()).then_some(t)
}

/// (ferramenta, detalhe) para mostrar no pedido de permissao.
fn permission_summary(tool_call: &Value) -> (String, String) {
    let tool = tool_call["name"].as_str().or(tool_call["kind"].as_str()).or(tool_call["title"].as_str()).unwrap_or("ferramenta").to_string();
    let detail = tool_call["rawInput"]["command"]
        .as_str()
        .or(tool_call["rawInput"]["filePath"].as_str())
        .or(tool_call["title"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| tool_call.to_string());
    (tool, detail)
}

/// Achata opcoes planas ou agrupadas (`group`) de uma `configOption` em `(value, name)`.
fn flatten_options(opt: &Value) -> Vec<(String, String)> {
    let items = opt["options"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut out = vec![];
    for o in items {
        if let Some(group) = o["options"].as_array() {
            for g in group {
                if let Some(v) = g["value"].as_str() {
                    out.push((v.to_string(), g["name"].as_str().unwrap_or(v).to_string()));
                }
            }
        } else if let Some(v) = o["value"].as_str() {
            out.push((v.to_string(), o["name"].as_str().unwrap_or(v).to_string()));
        }
    }
    out
}

/// `session/set_config_option` para a opcao de `category`, validando `wanted` contra as opcoes oferecidas.
fn config_request(result: &Value, session_id: &str, category: &str, what: &str, wanted: &str) -> Result<Option<(&'static str, Value)>> {
    let opt = result["configOptions"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["category"] == category || o["id"] == category))
        .ok_or_else(|| Error::Unsupported(format!("a CLI nao anuncia opcao de {what} (configOptions category={category})")))?;
    if opt["currentValue"] == wanted {
        return Ok(None);
    }
    let found = flatten_options(opt).iter().any(|(v, _)| v == wanted);
    if !found {
        return Err(Error::Unsupported(format!("{what} '{wanted}' nao esta entre as opcoes oferecidas pela CLI")));
    }
    Ok(Some(("session/set_config_option", json!({ "sessionId": session_id, "configId": opt["id"], "value": wanted }))))
}

/// `session/update` -> eventos. Variante desconhecida ou malformada vira `Raw`, nunca erro.
fn map_update(cli: &str, u: &Value, turn: u64) -> Vec<Event> {
    let raw = || vec![Event::Raw { cli: cli.to_string(), payload: u.clone() }];
    match u["sessionUpdate"].as_str().unwrap_or("") {
        "agent_message_chunk" => match u["content"]["text"].as_str() {
            Some(t) => vec![Event::MessageDelta { id: format!("a{turn}"), role: Role::Assistant, text: t.into() }],
            None => raw(),
        },
        "agent_thought_chunk" => match u["content"]["text"].as_str() {
            Some(t) => vec![Event::MessageDelta { id: format!("t{turn}"), role: Role::Reasoning, text: t.into() }],
            None => raw(),
        },
        "tool_call" => {
            let id = text(&u["toolCallId"]);
            let name = u["name"].as_str().or(u["kind"].as_str()).or(u["title"].as_str()).unwrap_or("ferramenta").to_string();
            let input = if u["rawInput"].is_null() { json!({ "title": u["title"], "kind": u["kind"] }) } else { u["rawInput"].clone() };
            let mut events = vec![Event::ToolStarted { id: id.clone(), name, input }];
            if matches!(u["status"].as_str(), Some("completed") | Some("failed")) {
                events.push(Event::ToolFinished { id, status: text(&u["status"]), output: tool_text(&u["content"]) });
            }
            events
        }
        "tool_call_update" => match u["status"].as_str() {
            Some(st @ ("completed" | "failed")) => vec![Event::ToolFinished {
                id: text(&u["toolCallId"]),
                status: st.into(),
                output: tool_text(&u["content"]).or_else(|| u["rawOutput"].as_str().map(str::to_string)),
            }],
            _ => vec![],
        },
        "available_commands_update" => match u["availableCommands"].as_array() {
            Some(items) => vec![Event::CommandsAvailable { commands: commands_from_acp(items) }],
            None => raw(),
        },
        _ => raw(),
    }
}

/// `availableCommands` do ACP -> comandos. O ACP nao diz a origem (`Unknown`); `input.hint` vira a dica.
/// Entradas sem `name` sao ignoradas.
fn commands_from_acp(items: &[Value]) -> Vec<CommandInfo> {
    items
        .iter()
        .filter_map(|c| {
            let name = c["name"].as_str().filter(|n| !n.is_empty())?;
            let hint = c["input"]["hint"].as_str().filter(|h| !h.trim().is_empty()).map(str::to_string);
            Some(CommandInfo { name: name.to_string(), description: text(&c["description"]), hint, source: CommandSource::Unknown })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permission_request(t: &mut Translator, id: Value) -> RequestOutcome {
        t.on_request(
            &id,
            "session/request_permission",
            &json!({
                "sessionId": "s",
                "toolCall": { "toolCallId": "c1", "kind": "edit", "title": "write a.txt", "rawInput": { "filePath": "a.txt" } },
                "options": [
                    { "optionId": "once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "always", "name": "Allow always", "kind": "allow_always" },
                    { "optionId": "reject", "name": "Reject", "kind": "reject_once" }
                ]
            }),
        )
    }

    #[test]
    fn chunks_viram_deltas_e_o_final_e_montado_no_fim_do_turno() {
        let mut t = Translator::new("opencode");
        assert_eq!(t.begin_turn(), vec![Event::Status { state: State::Working, detail: None }]);
        let chunk = |s: &str| json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": s } } });
        let d1 = t.on_notification("session/update", &chunk("Ol"));
        t.on_notification("session/update", &chunk("a"));
        assert_eq!(d1, vec![Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "Ol".into() }]);
        let fim = t.finish_turn(Ok(json!({ "stopReason": "end_turn" })));
        assert_eq!(
            fim,
            vec![
                Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "Ola".into() },
                Event::TurnFinished { ok: true, error: None },
                Event::Status { state: State::Idle, detail: None },
            ]
        );
    }

    #[test]
    fn o_texto_acumulado_nao_vaza_para_o_turno_seguinte() {
        let mut t = Translator::new("x");
        t.begin_turn();
        t.on_notification("session/update", &json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "text": "um" } } }));
        t.finish_turn(Ok(json!({ "stopReason": "end_turn" })));
        t.begin_turn();
        let fim = t.finish_turn(Ok(json!({ "stopReason": "end_turn" })));
        assert!(!fim.iter().any(|e| matches!(e, Event::MessageFinal { .. })), "turno vazio nao deve ter mensagem final: {fim:?}");
    }

    #[test]
    fn parada_por_recusa_ou_cancelamento_e_turno_com_erro() {
        let mut t = Translator::new("x");
        t.begin_turn();
        let fim = t.finish_turn(Ok(json!({ "stopReason": "refusal" })));
        assert!(fim.contains(&Event::TurnFinished { ok: false, error: Some("refusal".into()) }));
        let fim = t.finish_turn(Err("conexao caiu".into()));
        assert!(fim.contains(&Event::TurnFinished { ok: false, error: Some("conexao caiu".into()) }));
    }

    #[test]
    fn ferramenta_inicia_e_termina() {
        let mut t = Translator::new("x");
        let inicio = t.on_notification(
            "session/update",
            &json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls", "kind": "execute", "status": "pending", "rawInput": { "command": "ls" } } }),
        );
        assert!(matches!(&inicio[..], [Event::ToolStarted { id, name, .. }] if id == "t1" && name == "execute"));
        let fim = t.on_notification(
            "session/update",
            &json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{ "type": "content", "content": { "type": "text", "text": "a b" } }] } }),
        );
        assert_eq!(fim, vec![Event::ToolFinished { id: "t1".into(), status: "completed".into(), output: Some("a b".into()) }]);
        let andamento = t.on_notification("session/update", &json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress" } }));
        assert!(andamento.is_empty());
    }

    /// S8: tipo desconhecido ou formato inesperado vira Raw, sem panico.
    #[test]
    fn desconhecido_vira_raw() {
        let mut t = Translator::new("x");
        for params in [json!({ "update": { "sessionUpdate": "variante_nova" } }), Value::Null, json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": 5 } })] {
            let ev = t.on_notification("session/update", &params);
            assert!(matches!(&ev[..], [Event::Raw { .. }]), "{params}: {ev:?}");
        }
        assert!(matches!(&t.on_notification("outra/coisa", &json!({}))[..], [Event::Raw { .. }]));
    }

    #[test]
    fn pedido_de_permissao_e_aprovado_com_a_opcao_allow_once() {
        let mut t = Translator::new("x");
        let out = permission_request(&mut t, json!(7));
        assert_eq!(out.error_reply, None);
        assert!(matches!(&out.events[0], Event::PermissionRequested { id, tool, detail, .. } if id == "7" && tool == "edit" && detail == "a.txt"));
        assert!(matches!(&out.events[1], Event::Status { state: State::WaitingPermission, .. }));
        let r = t.respond_permission("7", Decision::Approve).unwrap();
        assert_eq!(r.request_id, json!(7));
        assert_eq!(r.result, json!({ "outcome": { "outcome": "selected", "optionId": "once" } }));
        assert!(!r.cancel_turn);
        assert!(matches!(&r.events[0], Event::PermissionResolved { id, decision } if id == "7" && decision == "approve"));
    }

    #[test]
    fn cada_decisao_escolhe_a_opcao_certa() {
        for (d, esperado) in [(Decision::ApproveForSession, "always"), (Decision::Deny, "reject")] {
            let mut t = Translator::new("x");
            permission_request(&mut t, json!(1));
            let r = t.respond_permission("1", d).unwrap();
            assert_eq!(r.result["outcome"]["optionId"], esperado, "{d:?}");
        }
        let mut t = Translator::new("x");
        permission_request(&mut t, json!(1));
        let r = t.respond_permission("1", Decision::Cancel).unwrap();
        assert_eq!(r.result, json!({ "outcome": { "outcome": "cancelled" } }));
        assert!(r.cancel_turn);
    }

    #[test]
    fn pedido_desconhecido_ou_ja_respondido_e_erro() {
        let mut t = Translator::new("x");
        assert!(matches!(t.respond_permission("nao-existe", Decision::Approve), Err(Error::State(_))));
        permission_request(&mut t, json!(1));
        t.respond_permission("1", Decision::Approve).unwrap();
        assert!(matches!(t.respond_permission("1", Decision::Approve), Err(Error::State(_))), "responder duas vezes deve falhar");
    }

    /// Correcao em relacao ao spike: decisao inaplicavel nao deve consumir o pedido.
    #[test]
    fn decisao_inaplicavel_nao_consome_o_pedido() {
        let mut t = Translator::new("x");
        t.on_request(
            &json!(3),
            "session/request_permission",
            &json!({ "toolCall": { "title": "x" }, "options": [{ "optionId": "so", "name": "Allow", "kind": "allow_once" }] }),
        );
        assert!(matches!(t.respond_permission("3", Decision::Deny), Err(Error::Unsupported(_))));
        assert!(t.respond_permission("3", Decision::Approve).is_ok(), "o pedido continua pendente");
    }

    #[test]
    fn pedido_nao_suportado_recebe_erro_para_a_cli_nao_travar() {
        let mut t = Translator::new("x");
        let out = t.on_request(&json!(9), "fs/read_text_file", &json!({ "path": "a" }));
        assert_eq!(out.error_reply, Some((-32601, "nao suportado pelo Luna")));
        assert!(matches!(&out.events[..], [Event::Raw { .. }]));
    }

    /// Lista sintetica (a fixture real tem `availableCommands` vazio): origem desconhecida, dica de `input.hint`.
    #[test]
    fn available_commands_update_vira_lista_de_comandos_sem_origem() {
        let mut t = Translator::new("opencode");
        let ev = t.on_notification(
            "session/update",
            &json!({ "sessionId": "s1", "update": { "sessionUpdate": "available_commands_update", "availableCommands": [
                { "name": "init", "description": "Cria o AGENTS.md" },
                { "name": "review", "description": "Revisa a branch", "input": { "hint": "branch" } },
                { "description": "sem nome, ignorado" }
            ] } }),
        );
        assert_eq!(
            ev,
            vec![Event::CommandsAvailable {
                commands: vec![
                    CommandInfo { name: "init".into(), description: "Cria o AGENTS.md".into(), hint: None, source: CommandSource::Unknown },
                    CommandInfo { name: "review".into(), description: "Revisa a branch".into(), hint: Some("branch".into()), source: CommandSource::Unknown },
                ]
            }]
        );
    }

    /// Lista vazia e um evento novo que substitui a anterior (nao e erro); sem o campo, vira `Raw`.
    #[test]
    fn lista_vazia_emite_evento_e_campo_ausente_vira_raw() {
        let mut t = Translator::new("antigravity");
        let vazia = t.on_notification("session/update", &json!({ "update": { "sessionUpdate": "available_commands_update", "availableCommands": [] } }));
        assert_eq!(vazia, vec![Event::CommandsAvailable { commands: vec![] }]);
        let sem_campo = t.on_notification("session/update", &json!({ "update": { "sessionUpdate": "available_commands_update" } }));
        assert!(matches!(&sem_campo[..], [Event::Raw { .. }]));
    }
}
