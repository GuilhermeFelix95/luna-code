//! Cliente JSON-RPC por linhas sobre stdio (formato do `codex app-server`: sem campo `jsonrpc`).

use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::ChildStdin,
    sync::{oneshot, Mutex},
    time::timeout,
};

/// Uma linha recebida da CLI, ja classificada. Linha invalida nunca derruba o adaptador.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    Response { id: Value, result: Result<Value, Value> },
    Notification { method: String, params: Value },
    /// Pedido do servidor para o cliente (ex.: aprovacao).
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

pub type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, Value>>>>>;

pub struct Rpc {
    stdin: Mutex<ChildStdin>,
    pub pending: Pending,
    next: AtomicI64,
    /// ACP e JSON-RPC 2.0 padrao (com `"jsonrpc":"2.0"`); o app-server do Codex omite o campo.
    jsonrpc: bool,
}

impl Rpc {
    /// Envelope sem o campo `jsonrpc` (Codex app-server).
    pub fn new(stdin: ChildStdin) -> Self {
        Self { stdin: Mutex::new(stdin), pending: Arc::default(), next: AtomicI64::new(1), jsonrpc: false }
    }

    /// JSON-RPC 2.0 padrao (ACP).
    pub fn new_v2(stdin: ChildStdin) -> Self {
        Self { jsonrpc: true, ..Self::new(stdin) }
    }

    async fn send(&self, v: &Value) -> Result<()> {
        let mut v = v.clone();
        if self.jsonrpc {
            v["jsonrpc"] = json!("2.0");
        }
        let mut line = serde_json::to_vec(&v)?;
        line.push(b'\n');
        let mut g = self.stdin.lock().await;
        g.write_all(&line).await?;
        g.flush().await?;
        Ok(())
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_timeout(method, params, Duration::from_secs(60)).await
    }

    pub async fn request_timeout(&self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.to_string(), tx);
        self.send(&json!({ "id": id, "method": method, "params": params })).await?;
        match timeout(limit, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => bail!("{method}: erro da CLI: {e}"),
            Ok(Err(_)) => bail!("{method}: conexao encerrada antes da resposta"),
            Err(_) => bail!("{method}: timeout de {}s", limit.as_secs()),
        }
    }

    pub async fn notify(&self, method: &str) -> Result<()> {
        self.send(&json!({ "method": method })).await
    }

    pub async fn notify_with(&self, method: &str, params: Value) -> Result<()> {
        self.send(&json!({ "method": method, "params": params })).await
    }

    pub async fn reply(&self, id: &Value, result: Value) -> Result<()> {
        self.send(&json!({ "id": id, "result": result })).await
    }

    pub async fn reply_error(&self, id: &Value, code: i64, message: &str) -> Result<()> {
        self.send(&json!({ "id": id, "error": { "code": code, "message": message } })).await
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
}
