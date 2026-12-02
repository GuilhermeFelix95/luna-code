//! Eventos que o daemon publica para a GUI e para o `run`.
//! O formato serializado (JSON) e parte do contrato: mudar nomes ou campos exige subir `PROTOCOL_VERSION`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Reasoning,
    System,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Working,
    WaitingPermission,
    Idle,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    SessionStarted { cli: String, session_ref: String, cwd: String },
    SessionResumed { session_ref: String, cwd: String },
    MessageDelta { id: String, role: Role, text: String },
    MessageFinal { id: String, role: Role, text: String },
    ToolStarted { id: String, name: String, input: Value },
    ToolFinished { id: String, status: String, output: Option<String> },
    PermissionRequested { id: String, tool: String, detail: String, options: Vec<String> },
    PermissionResolved { id: String, decision: String },
    Status { state: State, detail: Option<String> },
    TurnFinished { ok: bool, error: Option<String> },
    ContextUsage { used: u64, limit: u64 },
    /// Payload original da CLI: so para depuracao e fixtures. A GUI ignora.
    Raw { cli: String, payload: Value },
}

impl Event {
    /// Verdadeiro para eventos persistidos no SQLite (com `seq`).
    /// `MessageDelta` e `Raw` sao volateis (`seq: null`) e ficam apenas em memoria.
    pub fn is_persisted(&self) -> bool {
        !matches!(self, Self::MessageDelta { .. } | Self::Raw { .. })
    }
}

/// Decisao do usuario sobre um pedido de permissao. No fio: `approve`, `approve_session`, `deny`, `cancel`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Decision {
    #[serde(rename = "approve")]
    Approve,
    #[serde(rename = "approve_session")]
    ApproveForSession,
    #[serde(rename = "deny")]
    Deny,
    /// Nega e interrompe o turno.
    #[serde(rename = "cancel")]
    Cancel,
}

impl Decision {
    /// Nome usado no protocolo (`permission.respond`).
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::ApproveForSession => "approve_session",
            Decision::Deny => "deny",
            Decision::Cancel => "cancel",
        }
    }

    /// Inverso de [`Decision::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "approve" => Decision::Approve,
            "approve_session" => Decision::ApproveForSession,
            "deny" => Decision::Deny,
            "cancel" => Decision::Cancel,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Fixa o formato no fio: a GUI e o daemon dependem destes nomes.
    #[test]
    fn formato_serializado_do_contrato() {
        let e = Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "oi".into() };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "message_delta", "id": "a1", "role": "assistant", "text": "oi" }));

        let e = Event::Status { state: State::WaitingPermission, detail: None };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "status", "state": "waiting_permission", "detail": null }));

        let e = Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a.txt".into(), options: vec!["approve".into(), "deny".into()] };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({ "type": "permission_requested", "id": "0", "tool": "edit", "detail": "a.txt", "options": ["approve", "deny"] })
        );

        let e = Event::TurnFinished { ok: false, error: Some("x".into()) };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "turn_finished", "ok": false, "error": "x" }));
    }

    /// O que o daemon serializa, a UI precisa conseguir ler de volta, para todos os eventos.
    #[test]
    fn todo_evento_faz_ida_e_volta_pelo_json() {
        let eventos = vec![
            Event::SessionStarted { cli: "opencode".into(), session_ref: "ses_1".into(), cwd: "C:\\p".into() },
            Event::SessionResumed { session_ref: "ses_1".into(), cwd: "C:\\p".into() },
            Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "oi".into() },
            Event::MessageFinal { id: "t1".into(), role: Role::Reasoning, text: "hm".into() },
            Event::ToolStarted { id: "c1".into(), name: "edit".into(), input: json!({ "p": 1 }) },
            Event::ToolFinished { id: "c1".into(), status: "completed".into(), output: Some("ok".into()) },
            Event::ToolFinished { id: "c2".into(), status: "failed".into(), output: None },
            Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a".into(), options: vec!["approve".into()] },
            Event::PermissionResolved { id: "0".into(), decision: "deny".into() },
            Event::Status { state: State::WaitingPermission, detail: None },
            Event::Status { state: State::Error, detail: Some("caiu".into()) },
            Event::TurnFinished { ok: true, error: None },
            Event::Raw { cli: "x".into(), payload: json!({ "a": [1, 2] }) },
        ];
        for e in eventos {
            let volta: Event = serde_json::from_value(serde_json::to_value(&e).unwrap()).unwrap();
            assert_eq!(volta, e);
        }
    }

    #[test]
    fn evento_desconhecido_ou_malformado_e_erro_e_nao_panico() {
        assert!(serde_json::from_value::<Event>(json!({ "type": "evento_novo" })).is_err());
        assert!(serde_json::from_value::<Event>(json!({ "type": "status" })).is_err());
        assert!(serde_json::from_value::<Event>(json!(42)).is_err());
    }

    #[test]
    fn decisao_ida_e_volta() {
        for d in [Decision::Approve, Decision::ApproveForSession, Decision::Deny, Decision::Cancel] {
            assert_eq!(Decision::parse(d.as_str()), Some(d));
            // O nome no fio (serde) e o de `as_str` precisam ser o mesmo.
            assert_eq!(serde_json::to_value(d).unwrap(), json!(d.as_str()));
            assert_eq!(serde_json::from_value::<Decision>(json!(d.as_str())).unwrap(), d);
        }
        assert_eq!(Decision::parse("talvez"), None);
        assert_eq!(Decision::parse(""), None);
    }

    #[test]
    fn apenas_eventos_finais_sao_persistidos() {
        assert!(Event::SessionStarted { cli: "x".into(), session_ref: "r".into(), cwd: "/p".into() }.is_persisted());
        assert!(Event::SessionResumed { session_ref: "r".into(), cwd: "/p".into() }.is_persisted());
        assert!(Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "ok".into() }.is_persisted());
        assert!(Event::TurnFinished { ok: true, error: None }.is_persisted());
        assert!(!Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "o".into() }.is_persisted());
        assert!(!Event::Raw { cli: "x".into(), payload: json!({}) }.is_persisted());
    }
}
