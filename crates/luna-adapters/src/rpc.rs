//! Cliente JSON-RPC 2.0 por linhas sobre o stdin do processo da CLI. A leitura (stdout) fica no
//! adaptador, que entrega as respostas por `pending`.

use crate::{record::Recorder, Error, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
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

pub(crate) type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<std::result::Result<Value, Value>>>>>;

pub(crate) struct Rpc {
    stdin: Mutex<ChildStdin>,
    pub(crate) pending: Pending,
    /// Ligado pelo leitor de stdout quando a CLI encerra. Checado sob o lock de `pending`, para que
    /// nenhum `request` fique esperando uma resposta que nunca vai chegar.
    closed: AtomicBool,
    next: AtomicI64,
    recorder: Option<Arc<Recorder>>,
}

/// Escrita recusada pelo pipe (`BrokenPipe`; no Windows, `ERROR_NO_DATA` vira o mesmo kind) quer dizer
/// que a CLI ja encerrou. E o mesmo caso de "encerrou antes de responder", nao um erro de E/S.
pub(crate) fn write_error(e: io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset => Error::Closed(format!("a CLI encerrou (escrita recusada: {e})")),
        _ => Error::Io(e),
    }
}

impl Rpc {
    pub(crate) fn new(stdin: ChildStdin, recorder: Option<Arc<Recorder>>) -> Self {
        Self { stdin: Mutex::new(stdin), pending: Arc::default(), closed: AtomicBool::new(false), next: AtomicI64::new(1), recorder }
    }

    async fn send(&self, mut v: Value) -> Result<()> {
        v["jsonrpc"] = json!("2.0");
        if let Some(r) = &self.recorder {
            r.record_out(&v);
        }
        let mut line = serde_json::to_vec(&v).map_err(|e| Error::Protocol(e.to_string()))?;
        line.push(b'\n');
        let mut g = self.stdin.lock().await;
        g.write_all(&line).await.map_err(write_error)?;
        g.flush().await.map_err(write_error)?;
        Ok(())
    }

    /// Marca a conexao como encerrada e solta os pendentes (quem espera falha agora).
    pub(crate) async fn close(&self) {
        let mut pending = self.pending.lock().await;
        self.closed.store(true, Ordering::SeqCst);
        pending.clear();
    }

    pub(crate) async fn request(&self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            if self.closed.load(Ordering::SeqCst) {
                return Err(Error::Closed(format!("{method}: a CLI encerrou antes de responder")));
            }
            pending.insert(id.to_string(), tx);
        }
        self.send(json!({ "id": id, "method": method, "params": params })).await?;
        match timeout(limit, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(Error::Protocol(format!("{method}: erro da CLI: {e}"))),
            Ok(Err(_)) => Err(Error::Closed(format!("{method}: a CLI encerrou antes de responder"))),
            Err(_) => Err(Error::Timeout(format!("{method}: sem resposta em {}s", limit.as_secs()))),
        }
    }

    pub(crate) async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send(json!({ "method": method, "params": params })).await
    }

    pub(crate) async fn reply(&self, id: &Value, result: Value) -> Result<()> {
        self.send(json!({ "id": id, "result": result })).await
    }

    pub(crate) async fn reply_error(&self, id: &Value, code: i64, message: &str) -> Result<()> {
        self.send(json!({ "id": id, "error": { "code": code, "message": message } })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_quebrado_e_cli_encerrada_e_outros_erros_de_e_s_continuam_io() {
        for kind in [io::ErrorKind::BrokenPipe, io::ErrorKind::ConnectionReset] {
            assert!(matches!(write_error(io::Error::from(kind)), Error::Closed(_)), "{kind:?} deve virar Closed");
        }
        assert!(matches!(write_error(io::Error::from(io::ErrorKind::PermissionDenied)), Error::Io(_)));
    }
}
