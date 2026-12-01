//! Tipos de modelos e erros tipados de CLI vindos do daemon (`models.list`, `session.*`).

use luna_ipc::client::{CallError, RpcError};
use luna_protocol::api::{error_code, ModelInfo};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliErrorInfo {
    pub code: Option<i64>,
    pub message: String,
    pub program: Option<String>,
    pub hint: Option<String>,
}

impl CliErrorInfo {
    pub fn from_call_error(err: &CallError) -> Self {
        match err {
            CallError::Rpc(RpcError { code, message, data }) => Self::from_rpc(*code, message.clone(), data),
            other => Self { code: None, message: other.to_string(), program: None, hint: None },
        }
    }

    pub fn from_rpc(code: i64, message: String, data: &Value) -> Self {
        let program = data.get("program").and_then(|v| v.as_str()).map(String::from);
        let hint = data.get("hint").and_then(|v| v.as_str()).map(String::from);
        Self { code: Some(code), message, program, hint }
    }

    pub fn is_not_installed(&self) -> bool {
        self.code == Some(error_code::CLI_NOT_INSTALLED)
    }

    pub fn is_not_authenticated(&self) -> bool {
        self.code == Some(error_code::CLI_NOT_AUTHENTICATED)
    }
}

#[derive(Debug, Clone)]
pub enum ModelsState {
    Loading,
    Ready(Vec<ModelInfo>),
    Error(CliErrorInfo),
}

impl ModelsState {
    pub fn is_not_installed(&self) -> bool {
        matches!(self, Self::Error(e) if e.is_not_installed())
    }

    pub fn models(&self) -> &[ModelInfo] {
        match self {
            Self::Ready(v) => v,
            _ => &[],
        }
    }

    pub fn find_model<'a>(&'a self, id_or_name: Option<&str>) -> Option<&'a ModelInfo> {
        let list = self.models();
        if let Some(target) = id_or_name {
            if let Some(m) = list.iter().find(|m| m.id == target || m.name == target) {
                return Some(m);
            }
        }
        list.iter().find(|m| m.default).or_else(|| list.first())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extrai_program_e_hint_de_erro_rpc() {
        let err = CliErrorInfo::from_rpc(error_code::CLI_NOT_INSTALLED, "missing".into(), &json!({"program": "agy"}));
        assert!(err.is_not_installed());
        assert_eq!(err.program.as_deref(), Some("agy"));

        let auth = CliErrorInfo::from_rpc(
            error_code::CLI_NOT_AUTHENTICATED,
            "auth".into(),
            &json!({"hint": "claude auth login"}),
        );
        assert!(auth.is_not_authenticated());
        assert_eq!(auth.hint.as_deref(), Some("claude auth login"));
    }
}
