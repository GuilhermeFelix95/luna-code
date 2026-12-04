//! Tipos do contrato dos metodos do IPC (specs/api/ipc-methods.md). Sem E/S: so estruturas, nomes de
//! metodo e codigos de erro, compartilhados pelo daemon e pelos clientes (UI e `luna run`).
//!
//! Campos desconhecidos sao ignorados ao ler (compatibilidade futura).

use crate::{Decision, Event, Question, State};
use serde::{Deserialize, Deserializer, Serialize};

/// Nomes dos metodos (cliente -> daemon).
pub mod method {
    pub const HELLO: &str = "daemon.hello";
    pub const SHUTDOWN: &str = "daemon.shutdown";
    pub const SESSION_CREATE: &str = "session.create";
    pub const SESSION_RESUME: &str = "session.resume";
    pub const SESSION_LIST: &str = "session.list";
    pub const SESSION_PROMPT: &str = "session.prompt";
    pub const SESSION_INTERRUPT: &str = "session.interrupt";
    pub const SESSION_SET_MODEL: &str = "session.set_model";
    pub const SESSION_SET_PERMISSION_MODE: &str = "session.set_permission_mode";
    pub const SESSION_RENAME: &str = "session.rename";
    pub const SESSION_CLOSE: &str = "session.close";
    pub const SESSION_CLEAR: &str = "session.clear";
    pub const SESSION_TRANSFER: &str = "session.transfer";
    pub const PERMISSION_RESPOND: &str = "permission.respond";
    pub const QUESTION_RESPOND: &str = "question.respond";
    pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
    pub const EVENTS_UNSUBSCRIBE: &str = "events.unsubscribe";
    pub const MODELS_LIST: &str = "models.list";
    pub const WORKSPACE_OPEN: &str = "workspace.open";
    pub const WORKSPACE_LIST: &str = "workspace.list";
    pub const WORKSPACE_UPDATE: &str = "workspace.update";
    pub const WORKSPACE_CLOSE: &str = "workspace.close";
    pub const HISTORY_SEARCH: &str = "history.search";
    pub const PERMISSION_RULE_LIST: &str = "permission_rule.list";
    pub const PERMISSION_RULE_CREATE: &str = "permission_rule.create";
    pub const PERMISSION_RULE_DELETE: &str = "permission_rule.delete";
    pub const STATE_SUBSCRIBE: &str = "state.subscribe";
    pub const COMPUTER_EXEC: &str = "computer.exec";
    pub const PLUGIN_LIST: &str = "plugin.list";
    pub const PLUGIN_INSTALL: &str = "plugin.install";
    pub const PLUGIN_REMOVE: &str = "plugin.remove";
    pub const PLUGIN_SET_ENABLED: &str = "plugin.set_enabled";
    pub const PLUGIN_RUN_ACTION: &str = "plugin.run_action";
    pub const PLUGIN_OPEN_PANE: &str = "plugin.open_pane";
    pub const PLUGIN_RUN_COMMAND: &str = "plugin.run_command";
    pub const PLUGIN_CONTROL_EMIT: &str = "plugin.control_emit";
    pub const PLUGIN_LOGS: &str = "plugin.logs";
    pub const PLUGIN_RELOAD: &str = "plugin.reload";
}

/// Nomes das notificacoes (daemon -> cliente, sem `id`).
pub mod notification {
    pub const EVENT: &str = "event";
    pub const SESSION_CLOSED: &str = "session.closed";
    pub const EVENTS_LAGGED: &str = "events.lagged";
    pub const WORKSPACE_CHANGED: &str = "workspace.changed";
    pub const SESSION_CHANGED: &str = "session.changed";
    pub const COMPUTER_CONTROL: &str = "computer.control";
    pub const PLUGIN_OUTPUT: &str = "plugin.output";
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
    pub const CLI_NOT_INSTALLED: i64 = -32008;
    pub const WORKSPACE_NOT_FOUND: i64 = -32009;
    pub const PROTOCOL_MISMATCH: i64 = -32010;
    pub const MODELS_UNAVAILABLE: i64 = -32011;
    pub const CLI_NOT_AUTHENTICATED: i64 = -32012;
}

/// Distingue campo ausente (`None`) de campo explicitamente `null` (`Some(None)`) no JSON.
fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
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
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// `"ask"` ou `"allow_all"` (padrao: `"allow_all"`).
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub worktree: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionResumeParams {
    pub cli: String,
    pub cwd: String,
    pub session_ref: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionTransferParams {
    pub session_id: String,
    pub cli: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerExecParams {
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerExecResult {
    pub result: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerControlNotification {
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionCreated {
    pub session_id: String,
    pub session_ref: String,
    pub cli: String,
    pub cwd: String,
    pub workspace_id: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionResumed {
    pub session_id: String,
    pub session_ref: String,
    pub cli: String,
    pub cwd: String,
    pub workspace_id: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    pub previous_session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionListParams {
    #[serde(default)]
    pub workspace_id: Option<String>,
}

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

/// Pergunta `AskUserQuestion` aguardando resposta (`session.list`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub id: String,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub workspace_id: String,
    pub cli: String,
    pub cwd: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    pub session_ref: String,
    pub state: SessionState,
    /// Ultimo `status` emitido pela sessao (`null` em sessao `inactive`).
    pub status: Option<State>,
    pub position: u32,
    pub title: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: String,
    pub previous_session_id: Option<String>,
    pub last_seq: u64,
    pub turn_active: bool,
    pub pending_permission: Option<PendingPermission>,
    #[serde(default)]
    pub pending_question: Option<PendingQuestion>,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSetModelParams {
    pub session_id: String,
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSetPermissionModeParams {
    pub session_id: String,
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRenameParams {
    pub session_id: String,
    pub title: String,
}

/// Parametros de `session.interrupt`, `session.close` e `events.unsubscribe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionIdParams {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionCleared {
    pub session_ref: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRespondParams {
    pub session_id: String,
    pub id: String,
    pub decision: Decision,
}

/// Resposta do cliente a uma pergunta. `cancelled` não existe aqui: é só desfecho do evento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionRespondOutcome {
    Answered,
    Dismissed,
}

/// Resposta a uma pergunta: `selected` são índices (base 0) em `options`; `other` é o texto de "Outro...".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswer {
    pub selected: Vec<u32>,
    #[serde(default)]
    pub other: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionRespondParams {
    pub session_id: String,
    pub id: String,
    pub outcome: QuestionRespondOutcome,
    /// Uma entrada por pergunta, na mesma ordem de `questions`. Vazio em `dismissed`.
    #[serde(default)]
    pub answers: Vec<QuestionAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubscribeParams {
    pub session_id: String,
    /// Recebe os eventos persistidos com `seq > from`. Padrao 0.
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
pub struct ModelsListParams {
    pub cli: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub efforts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelsListResult {
    pub models: Vec<ModelInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceState {
    Open,
    Closed,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub workspace_id: String,
    pub path: String,
    pub name: String,
    pub state: WorkspaceState,
    pub position: u32,
    pub active: bool,
    pub active_session_id: Option<String>,
    #[serde(default = "default_true")]
    pub history_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceOpenParams {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceResult {
    pub workspace: WorkspaceInfo,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WorkspaceListParams {
    #[serde(default)]
    pub include_closed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceListResult {
    pub workspaces: Vec<WorkspaceInfo>,
    pub active_workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceUpdateParams {
    pub workspace_id: String,
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub position: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub active_session_id: Option<Option<String>>,
    #[serde(default)]
    pub session_order: Option<Vec<String>>,
    #[serde(default)]
    pub history_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceCloseParams {
    pub workspace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistorySearchParams {
    pub query: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub cli: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryHit {
    pub session_id: String,
    pub workspace_id: String,
    pub cli: String,
    pub session_title: Option<String>,
    pub message_id: String,
    pub role: crate::Role,
    pub snippet: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistorySearchResult {
    pub hits: Vec<HistoryHit>,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRuleInfo {
    pub id: String,
    pub workspace_id: String,
    pub cli: String,
    pub pattern: String,
    pub decision: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRuleListParams {
    pub workspace_id: String,
    #[serde(default)]
    pub cli: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRuleListResult {
    pub rules: Vec<PermissionRuleInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRuleCreateParams {
    pub workspace_id: String,
    pub cli: String,
    pub pattern: String,
    pub decision: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRuleResult {
    pub rule: PermissionRuleInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRuleDeleteParams {
    pub id: String,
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

/// Parametros da notificacao `event`. `seq` e `None` (`null`) para eventos volateis (`message_delta`, `raw`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventNotification {
    pub session_id: String,
    pub seq: Option<u64>,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceChangedNotification {
    pub kind: String,
    pub workspace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionChangedNotification {
    pub kind: String,
    pub session_id: String,
    pub workspace_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::QuestionOption;
    use serde_json::json;

    fn volta<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(v: T) {
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(serde_json::from_value::<T>(json).unwrap(), v);
    }

    #[test]
    fn todos_os_tipos_fazem_ida_e_volta() {
        volta(HelloParams { client_name: "x".into(), client_version: "1".into(), protocol_version: 1 });
        volta(HelloResult { protocol_version: 1, daemon_version: "0.1".into(), pid: 7, sessions: 2 });
        volta(SessionCreateParams { cli: "opencode".into(), cwd: "C:\\p".into(), workspace_id: Some("w1".into()), model: None, effort: None, permission_mode: Some("allow_all".into()), worktree: true });
        volta(SessionResumeParams { cli: "opencode".into(), cwd: "/p".into(), session_ref: "ses".into() });
        volta(SessionCreated { session_id: "s1".into(), session_ref: "ses".into(), cli: "antigravity".into(), cwd: "/p".into(), workspace_id: "w1".into(), worktree_path: Some("/p/.luna/worktrees/s1".into()) });
        volta(SessionResumed { session_id: "s2".into(), session_ref: "ses2".into(), cli: "antigravity".into(), cwd: "/p".into(), workspace_id: "w1".into(), worktree_path: None, previous_session_id: Some("s1".into()) });
        volta(SessionListParams { workspace_id: Some("w1".into()) });
        volta(SessionListResult {
            sessions: vec![SessionInfo {
                session_id: "s1".into(),
                workspace_id: "w1".into(),
                cli: "opencode".into(),
                cwd: "/p".into(),
                worktree_path: None,
                session_ref: "ses".into(),
                state: SessionState::Active,
                status: Some(State::WaitingPermission),
                position: 0,
                title: Some("Corrigir login".into()),
                model: Some("claude-sonnet-5-5".into()),
                effort: Some("high".into()),
                permission_mode: "allow_all".into(),
                previous_session_id: None,
                last_seq: 9,
                turn_active: true,
                pending_permission: Some(PendingPermission { id: "0".into(), tool: "edit".into(), detail: "a.txt".into() }),
                pending_question: Some(PendingQuestion {
                    id: "q1".into(),
                    questions: vec![Question {
                        header: "Cor".into(),
                        question: "Qual cor?".into(),
                        options: vec![QuestionOption { label: "Azul".into(), description: String::new() }],
                        multi_select: false,
                    }],
                }),
            }],
        });
        volta(SessionSetModelParams { session_id: "s1".into(), model: "m1".into(), effort: Some("low".into()) });
        volta(SessionSetPermissionModeParams { session_id: "s1".into(), mode: "ask".into() });
        volta(SessionRenameParams { session_id: "s1".into(), title: "Novo".into() });
        volta(PermissionRespondParams { session_id: "s1".into(), id: "0".into(), decision: Decision::ApproveForSession });
        volta(QuestionRespondParams { session_id: "s1".into(), id: "q1".into(), outcome: QuestionRespondOutcome::Dismissed, answers: vec![] });
        volta(SubscribeResult { replaying: 3, first_seq: 1, last_seq: 3, truncated: false });
        volta(ModelsListParams { cli: "antigravity".into(), cwd: None, refresh: true });
        volta(ModelsListResult {
            models: vec![ModelInfo { id: "gemini-4-neon".into(), name: "Gemini 4 Neon".into(), default: true, efforts: vec!["low".into(), "high".into()] }],
        });
        volta(WorkspaceOpenParams { path: "C:\\p".into() });
        volta(WorkspaceListParams { include_closed: false });
        volta(WorkspaceListResult {
            workspaces: vec![WorkspaceInfo {
                workspace_id: "w1".into(),
                path: "C:\\p".into(),
                name: "p".into(),
                state: WorkspaceState::Open,
                position: 0,
                active: true,
                active_session_id: Some("s1".into()),
                history_enabled: true,
            }],
            active_workspace_id: Some("w1".into()),
        });
        volta(EventNotification { session_id: "s1".into(), seq: Some(2), event: Event::TurnFinished { ok: true, error: None } });
        volta(EventNotification { session_id: "s1".into(), seq: None, event: Event::MessageDelta { id: "a1".into(), role: crate::Role::Assistant, text: "oi".into() } });
    }

    #[test]
    fn workspace_update_distingue_ausente_de_nulo() {
        let omitido: WorkspaceUpdateParams = serde_json::from_value(json!({ "workspace_id": "w1", "active": true })).unwrap();
        assert_eq!(omitido.active_session_id, None);
        let nulo: WorkspaceUpdateParams = serde_json::from_value(json!({ "workspace_id": "w1", "active_session_id": null })).unwrap();
        assert_eq!(nulo.active_session_id, Some(None));
        let valor: WorkspaceUpdateParams = serde_json::from_value(json!({ "workspace_id": "w1", "active_session_id": "s2" })).unwrap();
        assert_eq!(valor.active_session_id, Some(Some("s2".into())));
    }

    /// Formato no fio (conferido contra o exemplo de specs/api/ipc-methods.md).
    #[test]
    fn formato_no_fio() {
        assert_eq!(
            serde_json::to_value(PermissionRespondParams { session_id: "s1".into(), id: "0".into(), decision: Decision::ApproveForSession }).unwrap(),
            json!({ "session_id": "s1", "id": "0", "decision": "approve_session" })
        );
        assert_eq!(
            serde_json::to_value(EventNotification { session_id: "s1".into(), seq: Some(2), event: Event::Status { state: State::Working, detail: None } }).unwrap(),
            json!({ "session_id": "s1", "seq": 2, "event": { "type": "status", "state": "working", "detail": null } })
        );
        assert_eq!(
            serde_json::to_value(EventNotification { session_id: "s1".into(), seq: None, event: Event::Raw { cli: "x".into(), payload: json!({}) } }).unwrap(),
            json!({ "session_id": "s1", "seq": null, "event": { "type": "raw", "cli": "x", "payload": {} } })
        );
        assert_eq!(serde_json::to_value(SessionState::Active).unwrap(), json!("active"));
        assert_eq!(serde_json::to_value(WorkspaceState::Open).unwrap(), json!("open"));
        assert_eq!(serde_json::to_value(OkResult::yes()).unwrap(), json!({ "ok": true }));
    }

    /// v2: `permission.respond` não tem mais `answers` (AskUserQuestion usa `question.respond`).
    /// O campo antigo é ignorado na leitura e nunca é escrito.
    #[test]
    fn permission_respond_sem_answers() {
        let p: PermissionRespondParams = serde_json::from_value(json!({ "session_id": "s1", "id": "0", "decision": "approve", "answers": { "Q?": "A" } })).unwrap();
        assert_eq!(p, PermissionRespondParams { session_id: "s1".into(), id: "0".into(), decision: Decision::Approve });
        assert_eq!(serde_json::to_value(&p).unwrap(), json!({ "session_id": "s1", "id": "0", "decision": "approve" }));
    }

    /// `question.respond`: formato no fio com índices e uma entrada por pergunta.
    #[test]
    fn question_respond_formato_no_fio() {
        let p = QuestionRespondParams {
            session_id: "s1".into(),
            id: "q1".into(),
            outcome: QuestionRespondOutcome::Answered,
            answers: vec![QuestionAnswer { selected: vec![0, 2], other: None }, QuestionAnswer { selected: vec![], other: Some("texto".into()) }],
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(
            v,
            json!({ "session_id": "s1", "id": "q1", "outcome": "answered", "answers": [{ "selected": [0, 2], "other": null }, { "selected": [], "other": "texto" }] })
        );
        assert_eq!(serde_json::from_value::<QuestionRespondParams>(v).unwrap(), p);
    }

    /// `answers` ausente vira lista vazia; campo desconhecido é ignorado.
    #[test]
    fn question_respond_tolerante_na_leitura() {
        let p: QuestionRespondParams = serde_json::from_value(json!({ "session_id": "s1", "id": "q1", "outcome": "dismissed", "campo_futuro": [1] })).unwrap();
        assert_eq!(p.outcome, QuestionRespondOutcome::Dismissed);
        assert!(p.answers.is_empty());
    }

    /// `cancelled` é desfecho do evento `question_resolved`, nunca resposta do cliente.
    #[test]
    fn question_respond_nao_aceita_cancelled() {
        assert!(serde_json::from_value::<QuestionRespondParams>(json!({ "session_id": "s1", "id": "q1", "outcome": "cancelled" })).is_err());
    }

    /// `pending_question` ausente em `session.list` lê como `None`.
    #[test]
    fn session_info_sem_pending_question_le_como_none() {
        let info = json!({
            "session_id": "s1", "workspace_id": "w1", "cli": "claude", "cwd": "/p", "session_ref": "r",
            "state": "inactive", "status": null, "position": 0, "title": null, "model": null, "effort": null,
            "permission_mode": "allow_all", "previous_session_id": null, "last_seq": 0, "turn_active": false,
            "pending_permission": null
        });
        assert_eq!(serde_json::from_value::<SessionInfo>(info).unwrap().pending_question, None);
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
        let todos = [
            PARSE_ERROR,
            INVALID_REQUEST,
            METHOD_NOT_FOUND,
            INVALID_PARAMS,
            SESSION_NOT_FOUND,
            CLI_UNSUPPORTED,
            ADAPTER_FAILED,
            PERMISSION_NOT_FOUND,
            TURN_IN_PROGRESS,
            DECISION_NOT_SUPPORTED,
            ALREADY_SUBSCRIBED,
            CLI_NOT_INSTALLED,
            WORKSPACE_NOT_FOUND,
            PROTOCOL_MISMATCH,
            MODELS_UNAVAILABLE,
            CLI_NOT_AUTHENTICATED,
        ];
        let mut ordenados = todos.to_vec();
        ordenados.sort();
        ordenados.dedup();
        assert_eq!(ordenados.len(), todos.len());
    }
}
