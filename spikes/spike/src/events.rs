//! Contrato de eventos do Luna (specs/api/protocol.md, secao 2).
//! A GUI so conhece estes eventos; nenhum formato de CLI atravessa esta fronteira.

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Reasoning,
    System,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Working,
    WaitingPermission,
    Idle,
    Error,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    SessionStarted { cli: String, session_ref: String, cwd: String },
    MessageDelta { id: String, role: Role, text: String },
    MessageFinal { id: String, role: Role, text: String },
    ToolStarted { id: String, name: String, input: Value },
    ToolFinished { id: String, status: String, output: Option<String> },
    PermissionRequested { id: String, tool: String, detail: String, options: Vec<String> },
    PermissionResolved { id: String, decision: String },
    Status { state: State, detail: Option<String> },
    TurnFinished { ok: bool, error: Option<String> },
    /// Payload original da CLI: so para depuracao e fixtures. A GUI ignora.
    Raw { cli: String, payload: Value },
}

/// Decisao do usuario sobre um pedido de permissao.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approve,
    ApproveForSession,
    Deny,
    /// Nega e interrompe o turno.
    Cancel,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::ApproveForSession => "approve_session",
            Decision::Deny => "deny",
            Decision::Cancel => "cancel",
        }
    }
}
