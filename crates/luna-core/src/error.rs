//! Erro de um metodo do IPC, ja no formato do JSON-RPC (codigos em `luna_protocol::api::error_code`).

use luna_protocol::api::error_code;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct RpcFailure {
    pub code: i64,
    pub message: String,
    pub data: Value,
}

impl RpcFailure {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: Value::Null }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(error_code::INVALID_PARAMS, message)
    }

    pub fn session_not_found(id: &str) -> Self {
        Self::new(error_code::SESSION_NOT_FOUND, format!("sessao desconhecida: {id}"))
    }

    /// Falha de um adaptador; `stderr` leva as ultimas linhas do stderr da CLI, quando houver.
    pub fn adapter_failed(message: impl Into<String>, stderr: Vec<String>) -> Self {
        Self::new(error_code::ADAPTER_FAILED, message).with_data(json!({ "stderr": stderr }))
    }

    /// O programa da CLI nao existe (`data: { cli, program }`). O daemon nunca instala nada.
    pub fn cli_not_installed(cli: &str, program: &str) -> Self {
        Self::new(error_code::CLI_NOT_INSTALLED, format!("CLI nao instalada: {cli} (programa `{program}` nao encontrado)"))
            .with_data(json!({ "cli": cli, "program": program }))
    }

    /// A CLI esta instalada, mas sem login (`data: { cli, hint }`).
    pub fn cli_not_authenticated(cli: &str, hint: &str) -> Self {
        Self::new(error_code::CLI_NOT_AUTHENTICATED, format!("CLI nao autenticada: {cli} (execute: {hint})"))
            .with_data(json!({ "cli": cli, "hint": hint }))
    }

    pub fn workspace_not_found(id: &str) -> Self {
        Self::new(error_code::WORKSPACE_NOT_FOUND, format!("workspace desconhecido ou fechado: {id}"))
    }

    pub fn models_unavailable(reason: &str, message: impl Into<String>, stderr: Vec<String>) -> Self {
        Self::new(error_code::MODELS_UNAVAILABLE, message).with_data(json!({ "reason": reason, "stderr": stderr }))
    }

    /// O objeto `error` do JSON-RPC.
    pub fn to_json(&self) -> Value {
        json!({ "code": self.code, "message": self.message, "data": self.data })
    }
}

impl std::fmt::Display for RpcFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for RpcFailure {}
