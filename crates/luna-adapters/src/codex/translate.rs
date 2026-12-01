//! Tradutor do `codex app-server` (JSON-RPC por stdio) -> eventos do Luna, sem E/S.
//!
//! Protocolo gerado pelo proprio binario: `codex app-server generate-json-schema`.

use crate::{Error, Result};
use luna_protocol::{api::ModelInfo, jsonrpc::id_key, Decision, Event, Role, State};
use serde_json::{json, Value};
use std::collections::HashMap;

const CLI: &str = "codex";
const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermKind {
    Command,
    FileChange,
}

/// Resultado de tratar um pedido vindo do servidor Codex.
#[derive(Debug, PartialEq)]
pub struct RequestOutcome {
    pub events: Vec<Event>,
    /// Quando o pedido nao e suportado: `(codigo, mensagem)` do erro a devolver, para a CLI nao travar.
    pub error_reply: Option<(i64, &'static str)>,
}

/// Resposta a enviar ao Codex depois de uma decisao do usuario.
#[derive(Debug, PartialEq)]
pub struct PermissionReply {
    pub request_id: Value,
    pub result: Value,
    pub events: Vec<Event>,
}

#[derive(Default)]
pub struct Translator {
    perms: HashMap<String, (Value, PermKind)>,
    current_turn: Option<String>,
}

impl Translator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current_turn(&self) -> Option<&str> {
        self.current_turn.as_deref()
    }

    /// Extrai modelos da resposta `model/list` do `codex app-server`, descartando modelos `hidden`.
    pub fn models_from_list(result: &Value) -> Result<Vec<ModelInfo>> {
        let data = result["data"]
            .as_array()
            .ok_or_else(|| Error::Protocol(format!("model/list sem data: {result}")))?;
        let mut out = vec![];
        for item in data {
            if item["hidden"].as_bool().unwrap_or(false) {
                continue;
            }
            let Some(id) = item["model"].as_str().or_else(|| item["id"].as_str()) else {
                continue;
            };
            let name = item["displayName"].as_str().unwrap_or(id).to_string();
            let default = item["isDefault"].as_bool().unwrap_or(false);
            let efforts = item["supportedReasoningEfforts"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            out.push(ModelInfo { id: id.to_string(), name, default, efforts });
        }
        Ok(out)
    }

    /// Notificacao do Codex -> eventos do Luna. Metodo desconhecido vira `Raw`, nunca erro.
    pub fn on_notification(&mut self, method: &str, params: &Value) -> Vec<Event> {
        match method {
            "turn/started" => {
                self.current_turn = params["turn"]["id"].as_str().map(str::to_string);
            }
            "turn/completed" => {
                self.current_turn = None;
            }
            _ => {}
        }
        map_notification(method, params)
    }

    /// Pedido do servidor Codex (ele espera resposta).
    pub fn on_request(&mut self, id: &Value, method: &str, params: &Value) -> RequestOutcome {
        match map_server_request(method, params) {
            Some((kind, tool, detail)) => {
                let key = id_key(id);
                self.perms.insert(key.clone(), (id.clone(), kind));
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
            None => RequestOutcome {
                events: vec![Event::Raw {
                    cli: CLI.into(),
                    payload: json!({ "unsupported_server_request": method, "params": params }),
                }],
                error_reply: Some((METHOD_NOT_FOUND, "nao suportado pelo Luna")),
            },
        }
    }

    /// Decisao do usuario sobre um pedido pendente.
    pub fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<PermissionReply> {
        let (request_id, _kind) = self
            .perms
            .remove(id)
            .ok_or_else(|| Error::State(format!("pedido de permissao desconhecido: {id}")))?;
        let wire = match decision {
            Decision::Approve => "accept",
            Decision::ApproveForSession => "acceptForSession",
            Decision::Deny => "decline",
            Decision::Cancel => "cancel",
        };
        Ok(PermissionReply {
            request_id,
            result: json!({ "decision": wire }),
            events: vec![
                Event::PermissionResolved { id: id.into(), decision: decision.as_str().into() },
                Event::Status { state: State::Working, detail: None },
            ],
        })
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn raw(method: &str, params: &Value) -> Event {
    Event::Raw { cli: CLI.into(), payload: json!({ "method": method, "params": params }) }
}

/// Notificacao do Codex -> eventos do Luna. Metodo desconhecido vira `Raw`, nunca erro.
pub fn map_notification(method: &str, p: &Value) -> Vec<Event> {
    match method {
        "turn/started" => vec![Event::Status { state: State::Working, detail: None }],
        "turn/completed" => {
            let status = p["turn"]["status"].as_str().unwrap_or("");
            let ok = status == "completed";
            let error = if ok {
                None
            } else if p["turn"]["error"].is_null() {
                Some(status.to_string())
            } else {
                Some(p["turn"]["error"].to_string())
            };
            vec![Event::TurnFinished { ok, error }, Event::Status { state: State::Idle, detail: None }]
        }
        "item/started" => map_item(&p["item"], true, method, p),
        "item/completed" => map_item(&p["item"], false, method, p),
        "item/agentMessage/delta" => {
            vec![Event::MessageDelta { id: s(&p["itemId"]), role: Role::Assistant, text: s(&p["delta"]) }]
        }
        "item/reasoning/summaryTextDelta" => {
            vec![Event::MessageDelta { id: s(&p["itemId"]), role: Role::Reasoning, text: s(&p["delta"]) }]
        }
        "error" => {
            let detail = p["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| p["error"].to_string());
            vec![Event::Status { state: State::Error, detail: Some(detail) }]
        }
        _ => vec![raw(method, p)],
    }
}

fn map_item(item: &Value, started: bool, method: &str, p: &Value) -> Vec<Event> {
    let id = s(&item["id"]);
    match item["type"].as_str().unwrap_or("") {
        "agentMessage" => {
            if started {
                vec![]
            } else {
                vec![Event::MessageFinal { id, role: Role::Assistant, text: s(&item["text"]) }]
            }
        }
        "userMessage" => {
            if started {
                vec![]
            } else {
                let text = item["content"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                vec![Event::MessageFinal { id, role: Role::User, text }]
            }
        }
        "commandExecution" => {
            if started {
                vec![Event::ToolStarted {
                    id,
                    name: "shell".into(),
                    input: json!({ "command": item["command"], "cwd": item["cwd"] }),
                }]
            } else {
                vec![Event::ToolFinished {
                    id,
                    status: s(&item["status"]),
                    output: item["aggregatedOutput"].as_str().map(str::to_string),
                }]
            }
        }
        "fileChange" => {
            if started {
                vec![Event::ToolStarted { id, name: "file_change".into(), input: item["changes"].clone() }]
            } else {
                vec![Event::ToolFinished { id, status: s(&item["status"]), output: None }]
            }
        }
        "mcpToolCall" => {
            if started {
                vec![Event::ToolStarted {
                    id,
                    name: format!("{}/{}", s(&item["server"]), s(&item["tool"])),
                    input: item["arguments"].clone(),
                }]
            } else {
                vec![Event::ToolFinished {
                    id,
                    status: s(&item["status"]),
                    output: (!item["result"].is_null()).then(|| item["result"].to_string()),
                }]
            }
        }
        _ => vec![raw(method, p)],
    }
}

/// Pedido do servidor -> `(tipo, ferramenta, detalhe)`. `None` = nao suportado.
pub fn map_server_request(method: &str, p: &Value) -> Option<(PermKind, String, String)> {
    match method {
        "item/commandExecution/requestApproval" => {
            let cmd = p["command"].as_str().unwrap_or("(comando nao informado)");
            let detail = match p["reason"].as_str() {
                Some(r) => format!("{cmd}  ({r})"),
                None => cmd.to_string(),
            };
            Some((PermKind::Command, "shell".into(), detail))
        }
        "item/fileChange/requestApproval" => {
            let detail = p["reason"].as_str().or(p["grantRoot"].as_str()).unwrap_or("alteracao de arquivos").to_string();
            Some((PermKind::FileChange, "file_change".into(), detail))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_da_mensagem_do_agente() {
        let mut t = Translator::new();
        let ev = t.on_notification("item/agentMessage/delta", &json!({ "delta": "oi", "itemId": "i1", "threadId": "t", "turnId": "u" }));
        assert_eq!(ev, vec![Event::MessageDelta { id: "i1".into(), role: Role::Assistant, text: "oi".into() }]);
    }

    #[test]
    fn comando_inicia_e_termina() {
        let mut t = Translator::new();
        let started = t.on_notification(
            "item/started",
            &json!({ "item": { "type": "commandExecution", "id": "c1", "command": "ls", "cwd": "C:/x" } }),
        );
        assert!(matches!(&started[0], Event::ToolStarted { name, .. } if name == "shell"));
        let done = t.on_notification(
            "item/completed",
            &json!({ "item": { "type": "commandExecution", "id": "c1", "status": "completed", "aggregatedOutput": "a b" } }),
        );
        assert_eq!(done, vec![Event::ToolFinished { id: "c1".into(), status: "completed".into(), output: Some("a b".into()) }]);
    }

    #[test]
    fn turno_inicia_rastreia_id_e_falha_vira_erro() {
        let mut t = Translator::new();
        assert_eq!(t.current_turn(), None);
        t.on_notification("turn/started", &json!({ "turn": { "id": "u1" } }));
        assert_eq!(t.current_turn(), Some("u1"));

        let ev = t.on_notification(
            "turn/completed",
            &json!({ "threadId": "t", "turn": { "id": "u1", "status": "failed", "items": [], "error": { "message": "boom" } } }),
        );
        assert_eq!(t.current_turn(), None);
        assert!(matches!(&ev[0], Event::TurnFinished { ok: false, error: Some(_) }));
        assert!(matches!(&ev[1], Event::Status { state: State::Idle, .. }));
    }

    /// Metodo ou item desconhecido vira Raw, sem panico e sem derrubar a GUI.
    #[test]
    fn desconhecido_vira_raw() {
        let mut t = Translator::new();
        assert!(matches!(&t.on_notification("metodo/que/nao/existe", &json!({ "x": 1 }))[0], Event::Raw { .. }));
        assert!(matches!(&t.on_notification("item/completed", &json!({ "item": { "type": "tipoNovo", "id": "z" } }))[0], Event::Raw { .. }));
        assert!(matches!(&t.on_notification("item/completed", &Value::Null)[0], Event::Raw { .. }));
    }

    #[test]
    fn pedidos_de_aprovacao_e_resposta() {
        let mut t = Translator::new();
        let out = t.on_request(
            &json!(7),
            "item/commandExecution/requestApproval",
            &json!({ "command": "rm x", "reason": "fora do sandbox" }),
        );
        assert!(out.error_reply.is_none());
        assert!(matches!(&out.events[0], Event::PermissionRequested { id, tool, detail, .. } if id == "7" && tool == "shell" && detail.contains("rm x") && detail.contains("fora do sandbox")));
        assert_eq!(out.events[1], Event::Status { state: State::WaitingPermission, detail: None });

        let reply = t.respond_permission("7", Decision::ApproveForSession).unwrap();
        assert_eq!(reply.result, json!({ "decision": "acceptForSession" }));
        assert_eq!(reply.events[0], Event::PermissionResolved { id: "7".into(), decision: "approve_session".into() });
        assert!(matches!(t.respond_permission("7", Decision::Deny), Err(Error::State(_))));

        let fc = t.on_request(&json!("s1"), "item/fileChange/requestApproval", &json!({ "grantRoot": "C:/p" }));
        assert!(fc.error_reply.is_none());

        let unsupported = t.on_request(&json!(9), "item/permissions/requestApproval", &json!({}));
        assert_eq!(unsupported.error_reply, Some((-32601, "nao suportado pelo Luna")));
    }

    #[test]
    fn model_list_descarta_hidden_e_extrai_efforts() {
        let resp = json!({
            "data": [
                {
                    "id": "gpt-5.3-codex",
                    "model": "gpt-5.3-codex",
                    "displayName": "GPT-5.3 Codex",
                    "hidden": false,
                    "isDefault": true,
                    "supportedReasoningEfforts": [
                        { "reasoningEffort": "low", "description": "fast" },
                        { "reasoningEffort": "high", "description": "deep" }
                    ]
                },
                {
                    "id": "interno",
                    "model": "interno",
                    "displayName": "Hidden",
                    "hidden": true,
                    "isDefault": false,
                    "supportedReasoningEfforts": []
                }
            ]
        });
        let models = Translator::models_from_list(&resp).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-5.3-codex");
        assert!(models[0].default);
        assert_eq!(models[0].efforts, vec!["low", "high"]);
    }
}
