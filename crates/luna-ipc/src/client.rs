//! Cliente JSON-RPC tipado do daemon (usado pela UI e pelo `luna run`). Uma tarefa le a conexao:
//! respostas vao para quem chamou e notificacoes do daemon chegam por um canal.
//!
//! Contrato: specs/api/ipc-methods.md. Os tipos estao em `luna_protocol::api`.

use crate::{connect, framing, Connection, Endpoint};
use luna_protocol::{
    api::{self, method, notification, *},
    jsonrpc::{classify, id_key, Incoming},
    plugins::PluginOutputNotification,
    Decision,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fmt, io,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex as StdMutex,
    },
};
use tokio::{
    io::{BufReader, WriteHalf},
    sync::{mpsc, oneshot, Mutex},
};

/// Erro JSON-RPC devolvido pelo daemon.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Value,
}

#[derive(Debug)]
pub enum CallError {
    /// O daemon respondeu com erro (ver `api::error_code`).
    Rpc(RpcError),
    Io(io::Error),
    /// A conexao terminou antes da resposta.
    Closed,
    /// A resposta nao tem o formato esperado.
    BadResponse(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Rpc(e) => write!(f, "erro {} do daemon: {}", e.code, e.message),
            CallError::Io(e) => write!(f, "erro de E/S: {e}"),
            CallError::Closed => f.write_str("a conexao com o daemon foi encerrada"),
            CallError::BadResponse(m) => write!(f, "resposta invalida do daemon: {m}"),
        }
    }
}

impl std::error::Error for CallError {}

impl From<io::Error> for CallError {
    fn from(e: io::Error) -> Self {
        CallError::Io(e)
    }
}

impl CallError {
    /// Codigo JSON-RPC, se o erro veio do daemon.
    pub fn code(&self) -> Option<i64> {
        match self {
            CallError::Rpc(e) => Some(e.code),
            _ => None,
        }
    }
}

/// Notificacao crua do daemon.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

/// Notificacao ja interpretada.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    Event(EventNotification),
    SessionClosed(SessionClosedNotification),
    EventsLagged(EventsLaggedNotification),
    ComputerControl(ComputerControlNotification),
    PluginOutput(PluginOutputNotification),
    /// Notificacao desconhecida (de um daemon mais novo): ignore.
    Unknown(Notification),
}

impl Notification {
    pub fn parse(self) -> ServerMessage {
        fn de<T: DeserializeOwned>(v: &Value) -> Option<T> {
            serde_json::from_value(v.clone()).ok()
        }
        let parsed = match self.method.as_str() {
            notification::EVENT => de(&self.params).map(ServerMessage::Event),
            notification::SESSION_CLOSED => de(&self.params).map(ServerMessage::SessionClosed),
            notification::EVENTS_LAGGED => de(&self.params).map(ServerMessage::EventsLagged),
            notification::COMPUTER_CONTROL => de(&self.params).map(ServerMessage::ComputerControl),
            notification::PLUGIN_OUTPUT => de(&self.params).map(ServerMessage::PluginOutput),
            _ => None,
        };
        parsed.unwrap_or(ServerMessage::Unknown(self))
    }
}

type Pending = Arc<StdMutex<HashMap<String, oneshot::Sender<Result<Value, CallError>>>>>;

pub struct Client {
    writer: Mutex<WriteHalf<Connection>>,
    pending: Pending,
    next: AtomicU64,
}

impl Client {
    /// Conecta ao daemon. Devolve o cliente e o canal de notificacoes. Deve rodar dentro de um runtime tokio.
    pub async fn connect(endpoint: &Endpoint) -> io::Result<(Client, mpsc::UnboundedReceiver<Notification>)> {
        let conn = connect(endpoint).await?;
        let (read, write) = tokio::io::split(conn);
        let pending: Pending = Arc::default();
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(read_loop(BufReader::new(read), pending.clone(), tx));
        Ok((Client { writer: Mutex::new(write), pending, next: AtomicU64::new(1) }, rx))
    }

    /// Chama um metodo com `params` ja em JSON.
    pub async fn call_raw(&self, method: &str, params: Value) -> Result<Value, CallError> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), tx);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let sent = {
            let mut w = self.writer.lock().await;
            framing::write_message(&mut *w, &msg).await
        };
        if let Err(e) = sent {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id.to_string());
            return Err(e.into());
        }
        rx.await.unwrap_or(Err(CallError::Closed))
    }

    /// Chama um metodo com parametros e resultado tipados.
    pub async fn call<P: Serialize, R: DeserializeOwned>(&self, method: &str, params: &P) -> Result<R, CallError> {
        let params = serde_json::to_value(params).map_err(|e| CallError::BadResponse(format!("parametros: {e}")))?;
        let value = self.call_raw(method, params).await?;
        serde_json::from_value(value).map_err(|e| CallError::BadResponse(format!("{method}: {e}")))
    }

    // ---- API v1, tipada ----

    pub async fn hello(&self, client_name: &str, client_version: &str) -> Result<HelloResult, CallError> {
        let p = HelloParams { client_name: client_name.into(), client_version: client_version.into(), protocol_version: luna_protocol::PROTOCOL_VERSION };
        self.call(method::HELLO, &p).await
    }

    pub async fn shutdown(&self) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::SHUTDOWN, &json!({})).await.map(|_| ())
    }

    pub async fn session_create(&self, cli: &str, cwd: &str) -> Result<SessionCreated, CallError> {
        self.session_create_with(SessionCreateParams {
            cli: cli.into(),
            cwd: cwd.into(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            worktree: false,
        })
        .await
    }

    pub async fn session_create_with(&self, params: SessionCreateParams) -> Result<SessionCreated, CallError> {
        self.call(method::SESSION_CREATE, &params).await
    }

    pub async fn session_resume(&self, cli: &str, cwd: &str, session_ref: &str) -> Result<SessionResumed, CallError> {
        self.call(method::SESSION_RESUME, &SessionResumeParams { cli: cli.into(), cwd: cwd.into(), session_ref: session_ref.into() }).await
    }

    pub async fn session_list(&self) -> Result<Vec<SessionInfo>, CallError> {
        self.session_list_in(None).await
    }

    pub async fn session_list_in(&self, workspace_id: Option<&str>) -> Result<Vec<SessionInfo>, CallError> {
        let p = SessionListParams { workspace_id: workspace_id.map(str::to_string) };
        Ok(self.call::<_, SessionListResult>(method::SESSION_LIST, &p).await?.sessions)
    }

    pub async fn session_prompt(&self, session_id: &str, text: &str) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::SESSION_PROMPT, &SessionPromptParams { session_id: session_id.into(), text: text.into() }).await.map(|_| ())
    }

    pub async fn session_interrupt(&self, session_id: &str) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::SESSION_INTERRUPT, &SessionIdParams { session_id: session_id.into() }).await.map(|_| ())
    }

    pub async fn session_set_model(&self, session_id: &str, model: &str, effort: Option<&str>) -> Result<(), CallError> {
        let p = SessionSetModelParams { session_id: session_id.into(), model: model.into(), effort: effort.map(str::to_string) };
        self.call::<_, OkResult>(method::SESSION_SET_MODEL, &p).await.map(|_| ())
    }

    pub async fn session_set_permission_mode(&self, session_id: &str, mode: &str) -> Result<(), CallError> {
        let p = SessionSetPermissionModeParams { session_id: session_id.into(), mode: mode.into() };
        self.call::<_, OkResult>(method::SESSION_SET_PERMISSION_MODE, &p).await.map(|_| ())
    }

    pub async fn session_rename(&self, session_id: &str, title: &str) -> Result<(), CallError> {
        let p = SessionRenameParams { session_id: session_id.into(), title: title.into() };
        self.call::<_, OkResult>(method::SESSION_RENAME, &p).await.map(|_| ())
    }

    pub async fn session_close(&self, session_id: &str) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::SESSION_CLOSE, &SessionIdParams { session_id: session_id.into() }).await.map(|_| ())
    }

    pub async fn session_clear(&self, session_id: &str) -> Result<String, CallError> {
        Ok(self
            .call::<_, SessionCleared>(method::SESSION_CLEAR, &SessionIdParams { session_id: session_id.into() })
            .await?
            .session_ref)
    }

    pub async fn session_transfer(&self, params: SessionTransferParams) -> Result<SessionResumed, CallError> {
        self.call(method::SESSION_TRANSFER, &params).await
    }

    pub async fn computer_exec(&self, cmd: &str, args: Vec<String>) -> Result<serde_json::Value, CallError> {
        let res: ComputerExecResult = self
            .call(method::COMPUTER_EXEC, &ComputerExecParams { cmd: cmd.to_string(), args })
            .await?;
        Ok(res.result)
    }

    pub async fn models_list(&self, cli: &str, cwd: Option<&str>, refresh: bool) -> Result<Vec<ModelInfo>, CallError> {
        let p = ModelsListParams { cli: cli.into(), cwd: cwd.map(str::to_string), refresh };
        Ok(self.call::<_, ModelsListResult>(method::MODELS_LIST, &p).await?.models)
    }

    pub async fn workspace_open(&self, path: &str) -> Result<WorkspaceInfo, CallError> {
        Ok(self.call::<_, WorkspaceResult>(method::WORKSPACE_OPEN, &WorkspaceOpenParams { path: path.into() }).await?.workspace)
    }

    pub async fn workspace_list(&self, include_closed: bool) -> Result<WorkspaceListResult, CallError> {
        self.call(method::WORKSPACE_LIST, &WorkspaceListParams { include_closed }).await
    }

    pub async fn workspace_update(&self, params: WorkspaceUpdateParams) -> Result<WorkspaceInfo, CallError> {
        Ok(self.call::<_, WorkspaceResult>(method::WORKSPACE_UPDATE, &params).await?.workspace)
    }

    pub async fn workspace_close(&self, workspace_id: &str) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::WORKSPACE_CLOSE, &WorkspaceCloseParams { workspace_id: workspace_id.into() }).await.map(|_| ())
    }

    pub async fn history_search(&self, params: HistorySearchParams) -> Result<HistorySearchResult, CallError> {
        self.call(method::HISTORY_SEARCH, &params).await
    }

    pub async fn permission_rule_list(&self, workspace_id: &str, cli: Option<&str>) -> Result<Vec<PermissionRuleInfo>, CallError> {
        let p = PermissionRuleListParams { workspace_id: workspace_id.into(), cli: cli.map(str::to_string) };
        Ok(self.call::<_, PermissionRuleListResult>(method::PERMISSION_RULE_LIST, &p).await?.rules)
    }

    pub async fn permission_rule_create(
        &self,
        workspace_id: &str,
        cli: &str,
        pattern: &str,
        decision: &str,
    ) -> Result<PermissionRuleInfo, CallError> {
        let p = PermissionRuleCreateParams {
            workspace_id: workspace_id.into(),
            cli: cli.into(),
            pattern: pattern.into(),
            decision: decision.into(),
        };
        Ok(self.call::<_, PermissionRuleResult>(method::PERMISSION_RULE_CREATE, &p).await?.rule)
    }

    pub async fn permission_rule_delete(&self, id: &str) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::PERMISSION_RULE_DELETE, &PermissionRuleDeleteParams { id: id.into() })
            .await
            .map(|_| ())
    }

    pub async fn state_subscribe(&self) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::STATE_SUBSCRIBE, &json!({})).await.map(|_| ())
    }

    pub async fn permission_respond(&self, session_id: &str, id: &str, decision: Decision) -> Result<(), CallError> {
        let p = PermissionRespondParams { session_id: session_id.into(), id: id.into(), decision };
        self.call::<_, OkResult>(method::PERMISSION_RESPOND, &p).await.map(|_| ())
    }

    /// `question.respond`: uma entrada em `answers` por pergunta (vazio em `dismissed`).
    pub async fn question_respond(
        &self,
        session_id: &str,
        id: &str,
        outcome: QuestionRespondOutcome,
        answers: Vec<QuestionAnswer>,
    ) -> Result<(), CallError> {
        let p = QuestionRespondParams { session_id: session_id.into(), id: id.into(), outcome, answers };
        self.call::<_, OkResult>(method::QUESTION_RESPOND, &p).await.map(|_| ())
    }

    pub async fn events_subscribe(&self, session_id: &str, from: u64) -> Result<SubscribeResult, CallError> {
        self.call(method::EVENTS_SUBSCRIBE, &SubscribeParams { session_id: session_id.into(), from }).await
    }

    pub async fn events_unsubscribe(&self, session_id: &str) -> Result<(), CallError> {
        self.call::<_, OkResult>(method::EVENTS_UNSUBSCRIBE, &SessionIdParams { session_id: session_id.into() }).await.map(|_| ())
    }
}

async fn read_loop(mut reader: BufReader<tokio::io::ReadHalf<Connection>>, pending: Pending, notifications: mpsc::UnboundedSender<Notification>) {
    while let Ok(Some(line)) = framing::read_line(&mut reader, framing::MAX_LINE_BYTES).await {
        if line.trim().is_empty() {
            continue;
        }
        match classify(&line) {
            Incoming::Response { id, result } => {
                let waiting = pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id_key(&id));
                if let Some(tx) = waiting {
                    let _ = tx.send(result.map_err(|e| {
                        CallError::Rpc(RpcError {
                            code: e["code"].as_i64().unwrap_or(0),
                            message: e["message"].as_str().unwrap_or("erro sem mensagem").to_string(),
                            data: e["data"].clone(),
                        })
                    }));
                }
            }
            Incoming::Notification { method, params } => {
                let _ = notifications.send(Notification { method, params });
            }
            // O daemon nao faz pedidos ao cliente na v1; lixo e ignorado.
            Incoming::Request { .. } | Incoming::Garbage(_) => {}
        }
    }
    // Conexao encerrada: quem ainda espera resposta recebe `Closed`.
    let waiting: Vec<_> = pending.lock().unwrap_or_else(|e| e.into_inner()).drain().map(|(_, tx)| tx).collect();
    for tx in waiting {
        let _ = tx.send(Err(CallError::Closed));
    }
}

/// Reexporta o modulo de contrato para quem so usa o cliente.
pub use api::error_code;
