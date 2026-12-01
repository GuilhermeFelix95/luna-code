//! Tipos do contrato dos metodos do IPC (specs/api/ipc-methods.md). Sem E/S: so estruturas, nomes de
//! metodo e codigos de erro, compartilhados pelo daemon e pelos clientes (UI e `luna run`).
//!
//! Campos desconhecidos sao ignorados ao ler (compatibilidade futura).

use crate::{Decision, Event, State};
use serde::{Deserialize, Serialize};

/// Nomes dos metodos (cliente -> daemon).
pub mod method {
    pub const HELLO: &str = "daemon.hello";
    pub const SHUTDOWN: &str = "daemon.shutdown";
    pub const SESSION_CREATE: &str = "session.create";
    pub const SESSION_RESUME: &str = "session.resume";
    pub const SESSION_LIST: &str = "session.list";
    pub const SESSION_PROMPT: &str = "session.prompt";
    pub const SESSION_INTERRUPT: &str = "session.interrupt";
    pub const SESSION_CLOSE: &str = "session.close";
    pub const PERMISSION_RESPOND: &str = "permission.respond";
    pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
    pub const EVENTS_UNSUBSCRIBE: &str = "events.unsubscribe";
}

/// Nomes das notificacoes (daemon -> cliente, sem `id`).
pub mod notification {
    pub const EVENT: &str = "event";
    pub const SESSION_CLOSED: &str = "session.closed";
    pub const EVENTS_LAGGED: &str = "events.lagged";
}

/// Codigos de erro JSON-RPC (padrao e do Luna).
pub mod error_code {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const SESSION_NOT_FOUND: i64 = -32001;
    pub const CLI_UNSUPPORTED: i64 = -32002;
    pub const ADAPTER_FAILED: i64 = -32003;
    pub const PERMISSION_NOT_FOUND: i64 = -32004;
    pub const TURN_IN_PROGRESS: i64 = -32005;
    pub const DECISION_NOT_SUPPORTED: i64 = -32006;
    pub const ALREADY_SUBSCRIBED: i64 = -32007;
    pub const PROTOCOL_MISMATCH: i64 = -32010;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloParams {
    pub client_name: String,
    pub client_version: String,
    pub protocol_version: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloResult {
    pub protocol_version: u32,
    pub daemon_version: String,
    pub pid: u32,
    pub sessions: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionCreateParams {
    pub cli: String,
    pub cwd: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// `"ask"` (padrao) ou `"allow_all"`.
    #[serde(default)]
    pub permission_mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionResumeParams {
    pub cli: String,
    pub cwd: String,
    pub session_ref: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionCreated {
    pub session_id: String,
    pub session_ref: String,
    pub cli: String,
    pub cwd: String,
}

/// `active` e a unica da v1; `inactive` (restaurada do banco) esta reservada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Active,
    Inactive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingPermission {
    pub id: String,
    pub tool: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub cli: String,
    pub cwd: String,
    pub session_ref: String,
    pub state: SessionState,
    /// Ultimo `status` emitido pela sessao.
    pub status: State,
    pub last_seq: u64,
    pub turn_active: bool,
    pub pending_permission: Option<PendingPermission>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionListResult {
    pub sessions: Vec<SessionInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionPromptParams {
    pub session_id: String,
    pub text: String,
}

/// Parametros de `session.interrupt`, `session.close` e `events.unsubscribe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionIdParams {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRespondParams {
    pub session_id: String,
    pub id: String,
    pub decision: Decision,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubscribeParams {
    pub session_id: String,
    /// Recebe os eventos com `seq > from`. Padrao 0 (tudo o que o daemon guarda).
    #[serde(default)]
    pub from: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubscribeResult {
    /// Quantos eventos do historico serao reenviados.
    pub replaying: u64,
    /// Menor `seq` ainda guardado.
    pub first_seq: u64,
    pub last_seq: u64,
    /// O historico pedido ja foi descartado em parte (`from + 1 < first_seq`).
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkResult {
    pub ok: bool,
}

impl OkResult {
    pub fn yes() -> Self {
        Self { ok: true }
    }
}

/// Parametros da notificacao `event`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventNotification {
    pub session_id: String,
    pub seq: u64,
    pub event: Event,
}

/// Parametros de `session.closed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionClosedNotification {
    pub session_id: String,
}

/// Parametros de `events.lagged`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventsLaggedNotification {
    pub session_id: String,
    pub last_seq: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn volta<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(v: T) {
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(serde_json::from_value::<T>(json).unwrap(), v);
    }

    #[test]
    fn todos_os_tipos_fazem_ida_e_volta() {
        volta(HelloParams { client_name: "x".into(), client_version: "1".into(), protocol_version: 1 });
        volta(HelloResult { protocol_version: 1, daemon_version: "0.1".into(), pid: 7, sessions: 2 });
        volta(SessionCreateParams { cli: "opencode".into(), cwd: "C:\\p".into(), model: None, effort: None, permission_mode: None });
        volta(SessionResumeParams { cli: "opencode".into(), cwd: "/p".into(), session_ref: "ses".into() });
        volta(SessionCreated { session_id: "s1".into(), session_ref: "ses".into(), cli: "gemini".into(), cwd: "/p".into() });
        volta(SessionListResult {
            sessions: vec![SessionInfo {
                session_id: "s1".into(),
                cli: "opencode".into(),
                cwd: "/p".into(),
                session_ref: "ses".into(),
                state: SessionState::Active,
                status: State::WaitingPermission,
                last_seq: 9,
                turn_active: true,
                pending_permission: Some(PendingPermission { id: "0".into(), tool: "edit".into(), detail: "a.txt".into() }),
            }],
        });
        volta(PermissionRespondParams { session_id: "s1".into(), id: "0".into(), decision: Decision::ApproveForSession });
        volta(SubscribeResult { replaying: 3, first_seq: 1, last_seq: 3, truncated: false });
        volta(EventNotification { session_id: "s1".into(), seq: 2, event: Event::TurnFinished { ok: true, error: None } });
    }

    /// Formato no fio (conferido contra o exemplo de specs/api/ipc-methods.md).
    #[test]
    fn formato_no_fio() {
        assert_eq!(
            serde_json::to_value(PermissionRespondParams { session_id: "s1".into(), id: "0".into(), decision: Decision::ApproveForSession }).unwrap(),
            json!({ "session_id": "s1", "id": "0", "decision": "approve_session" })
        );
        assert_eq!(
            serde_json::to_value(EventNotification { session_id: "s1".into(), seq: 2, event: Event::Status { state: State::Working, detail: None } }).unwrap(),
            json!({ "session_id": "s1", "seq": 2, "event": { "type": "status", "state": "working", "detail": null } })
        );
        assert_eq!(serde_json::to_value(SessionState::Active).unwrap(), json!("active"));
        assert_eq!(serde_json::to_value(OkResult::yes()).unwrap(), json!({ "ok": true }));
    }

    #[test]
    fn campos_desconhecidos_sao_ignorados_e_from_tem_padrao() {
        let p: SubscribeParams = serde_json::from_value(json!({ "session_id": "s1", "campo_futuro": [1] })).unwrap();
        assert_eq!(p, SubscribeParams { session_id: "s1".into(), from: 0 });
    }

    #[test]
    fn parametro_ausente_ou_de_tipo_errado_e_erro() {
        assert!(serde_json::from_value::<SessionCreateParams>(json!({ "cli": "opencode" })).is_err());
        assert!(serde_json::from_value::<SessionPromptParams>(json!({ "session_id": 5, "text": "x" })).is_err());
        assert!(serde_json::from_value::<PermissionRespondParams>(json!({ "session_id": "s", "id": "0", "decision": "talvez" })).is_err());
    }

    #[test]
    fn codigos_de_erro_sao_unicos() {
        use error_code::*;
        let todos = [PARSE_ERROR, INVALID_REQUEST, METHOD_NOT_FOUND, INVALID_PARAMS, SESSION_NOT_FOUND, CLI_UNSUPPORTED, ADAPTER_FAILED, PERMISSION_NOT_FOUND, TURN_IN_PROGRESS, DECISION_NOT_SUPPORTED, ALREADY_SUBSCRIBED, PROTOCOL_MISMATCH];
        let mut ordenados = todos.to_vec();
        ordenados.sort();
        ordenados.dedup();
        assert_eq!(ordenados.len(), todos.len());
    }
}
