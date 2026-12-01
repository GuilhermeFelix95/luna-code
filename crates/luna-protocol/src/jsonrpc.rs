//! Classificacao de linhas JSON-RPC (uma mensagem por linha). Funciona para o dialeto sem o campo
//! `jsonrpc` (Codex app-server) e para o JSON-RPC 2.0 padrao (ACP e IPC do Luna).
//! Uma linha invalida nunca derruba quem le: vira `Garbage`.

use serde_json::Value;

#[derive(Debug, PartialEq)]
pub enum Incoming {
    Response { id: Value, result: Result<Value, Value> },
    Notification { method: String, params: Value },
    /// Pedido de quem esta do outro lado (ex.: aprovacao pedida pela CLI).
    Request { id: Value, method: String, params: Value },
    Garbage(String),
}

pub fn classify(line: &str) -> Incoming {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Incoming::Garbage(line.to_string());
    };
    let Some(obj) = v.as_object() else {
        return Incoming::Garbage(line.to_string());
    };
    let method = obj.get("method").and_then(Value::as_str).map(str::to_string);
    let id = obj.get("id").cloned();
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    match (method, id) {
        (Some(method), Some(id)) => Incoming::Request { id, method, params },
        (Some(method), None) => Incoming::Notification { method, params },
        (None, Some(id)) => {
            if let Some(err) = obj.get("error") {
                Incoming::Response { id, result: Err(err.clone()) }
            } else if let Some(res) = obj.get("result") {
                Incoming::Response { id, result: Ok(res.clone()) }
            } else {
                Incoming::Garbage(line.to_string())
            }
        }
        (None, None) => Incoming::Garbage(line.to_string()),
    }
}

/// Chave estavel para um id JSON-RPC (string ou inteiro).
pub fn id_key(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifica_os_quatro_tipos() {
        assert!(matches!(classify(r#"{"id":1,"result":{}}"#), Incoming::Response { result: Ok(_), .. }));
        assert!(matches!(classify(r#"{"id":1,"error":{"code":-1,"message":"x"}}"#), Incoming::Response { result: Err(_), .. }));
        assert!(matches!(classify(r#"{"method":"turn/started","params":{}}"#), Incoming::Notification { .. }));
        assert!(matches!(classify(r#"{"id":"a","method":"item/commandExecution/requestApproval","params":{}}"#), Incoming::Request { .. }));
    }

    /// S8: saida inesperada nunca causa panico; vira Garbage.
    #[test]
    fn linha_invalida_vira_garbage() {
        for l in ["", "nao e json", "[1,2,3]", "42", r#"{"foo":"bar"}"#, r#"{"id":1}"#] {
            assert!(matches!(classify(l), Incoming::Garbage(_)), "linha: {l:?}");
        }
    }

    #[test]
    fn chave_de_id() {
        assert_eq!(id_key(&serde_json::json!(7)), "7");
        assert_eq!(id_key(&serde_json::json!("abc")), "abc");
    }
}
