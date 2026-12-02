//! Servidor JSON-RPC do daemon sobre o `luna-ipc`. Traduz linhas JSON para chamadas do [`Core`] e
//! entrega as respostas e as notificacoes. Requisicoes da mesma conexao rodam de forma concorrente.

use crate::{
    core::MODELS_CACHE_TTL_SECS,
    error::RpcFailure,
    session::{Broadcast, Logged},
    Core,
};
use luna_ipc::{framing, Connection, Listener};
use luna_protocol::{
    api::{
        error_code, method, notification, EventNotification, EventsLaggedNotification, HelloParams, ModelsListParams, OkResult,
        PermissionRespondParams, QuestionRespondParams, SessionClosedNotification, SessionCreateParams, SessionIdParams, SessionListParams, SessionPromptParams,
        SessionRenameParams, SessionResumeParams, SessionSetModelParams, SessionSetPermissionModeParams, SubscribeParams, SubscribeResult,
        WorkspaceCloseParams, WorkspaceListParams, WorkspaceOpenParams, WorkspaceUpdateParams,
    },
    jsonrpc::{classify, Incoming},
    Event,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};
use tokio::{
    io::{BufReader, WriteHalf},
    sync::{broadcast::error::RecvError, oneshot, watch, Mutex},
    task::{JoinHandle, JoinSet},
};

type Writer = Arc<Mutex<WriteHalf<Connection>>>;

/// Tempo maximo para as conexoes terminarem de entregar `session.closed` no encerramento.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Aceita conexoes ate `daemon.shutdown`. No encerramento: fecha as sessoes, deixa cada conexao
/// entregar o `session.closed` aos seus assinantes, fecha as conexoes e so entao retorna, para que o
/// endpoint fique livre (uma conexao solta continuaria segurando o nome do pipe).
pub async fn serve(core: Arc<Core>, mut listener: Listener) -> io::Result<()> {
    let (stop_tx, stop_rx) = watch::channel(false);
    let mut connections: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let conn = accepted?;
                connections.spawn(handle_connection(core.clone(), conn, stop_rx.clone()));
            }
            // Recolhe as conexoes que ja terminaram (sem isso a lista cresceria para sempre).
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            _ = core.wait_shutdown() => break,
        }
    }
    core.close_all().await;
    let _ = stop_tx.send(true);
    // Fecha o endpoint para novos clientes enquanto as conexoes existentes terminam.
    drop(listener);
    let drained = tokio::time::timeout(SHUTDOWN_GRACE, async { while connections.join_next().await.is_some() {} }).await;
    if drained.is_err() {
        connections.abort_all();
    }
    Ok(())
}

type Subscriptions = Arc<StdMutex<HashMap<String, JoinHandle<()>>>>;

struct CallOutcome {
    value: Value,
    shutdown: bool,
    release: Option<oneshot::Sender<()>>,
}

async fn send(writer: &Writer, msg: &Value) -> io::Result<()> {
    let mut w = writer.lock().await;
    framing::write_message(&mut *w, msg).await
}

fn response(id: Value, result: Result<Value, RpcFailure>) -> Value {
    match result {
        Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e.to_json() }),
    }
}

async fn handle_connection(core: Arc<Core>, conn: Connection, mut stop: watch::Receiver<bool>) {
    let (read, write) = tokio::io::split(conn);
    let mut reader = BufReader::new(read);
    let writer: Writer = Arc::new(Mutex::new(write));
    let subscriptions: Subscriptions = Arc::default();
    let mut tasks: JoinSet<()> = JoinSet::new();

    loop {
        let read = tokio::select! {
            r = framing::read_line(&mut reader, framing::MAX_LINE_BYTES) => r,
            Some(_) = tasks.join_next(), if !tasks.is_empty() => continue,
            // Daemon encerrando: sai do laco; as assinaturas terminam de entregar `session.closed` abaixo.
            _ = stop.changed() => break,
        };
        let line = match read {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                // Linha grande demais ou que nao e UTF-8: responde e fecha (a conexao nao e confiavel).
                let err = RpcFailure::new(error_code::INVALID_REQUEST, e.to_string());
                let _ = send(&writer, &response(Value::Null, Err(err))).await;
                break;
            }
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        match classify(&line) {
            Incoming::Request { id, method, params } => {
                let core = core.clone();
                let writer = writer.clone();
                let subscriptions = subscriptions.clone();
                tasks.spawn(async move {
                    let (reply, shutdown, release) = match call(&core, &writer, &subscriptions, &method, params).await {
                        Ok(out) => (response(id, Ok(out.value)), out.shutdown, out.release),
                        Err(e) => (response(id, Err(e)), false, None),
                    };
                    let _ = send(&writer, &reply).await;
                    if let Some(go) = release {
                        let _ = go.send(());
                    }
                    if shutdown {
                        core.request_shutdown();
                    }
                });
            }
            Incoming::Garbage(raw) => {
                let code = if serde_json::from_str::<Value>(&raw).is_err() { error_code::PARSE_ERROR } else { error_code::INVALID_REQUEST };
                if send(&writer, &response(Value::Null, Err(RpcFailure::new(code, "requisicao JSON-RPC invalida"))))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            // O cliente nao envia notificacoes nem respostas na v1.
            Incoming::Notification { .. } | Incoming::Response { .. } => {}
        }
    }
    tasks.abort_all();
    let drained: Vec<JoinHandle<()>> = subscriptions.lock().unwrap_or_else(|e| e.into_inner()).drain().map(|(_, h)| h).collect();
    if *stop.borrow() {
        // Encerramento do daemon: as sessoes ja foram fechadas e cada encaminhador esta entregando
        // `session.closed`; espera (com limite) antes de soltar a conexao.
        for handle in drained {
            if tokio::time::timeout(SHUTDOWN_GRACE, handle).await.is_err() {
                // estourou o limite: o `JoinHandle` consumido pelo timeout ja foi solto
            }
        }
    } else {
        for handle in drained {
            handle.abort();
        }
    }
}

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, RpcFailure> {
    let params = if params.is_null() { json!({}) } else { params };
    serde_json::from_value(params).map_err(|e| RpcFailure::invalid_params(e.to_string()))
}

fn json_of<T: Serialize>(v: T) -> Result<Value, RpcFailure> {
    serde_json::to_value(v).map_err(|e| RpcFailure::new(error_code::INVALID_REQUEST, format!("falha ao serializar a resposta: {e}")))
}

/// Executa um metodo. Devolve o resultado, se o daemon deve encerrar e eventual sinal de `subscribe`.
async fn call(core: &Arc<Core>, writer: &Writer, subscriptions: &Subscriptions, name: &str, params: Value) -> Result<CallOutcome, RpcFailure> {
    let mut release = None;
    let value = match name {
        method::HELLO => json_of(core.hello(parse::<HelloParams>(params)?)?)?,
        method::SHUTDOWN => return Ok(CallOutcome { value: json_of(OkResult::yes())?, shutdown: true, release: None }),
        method::SESSION_CREATE => json_of(core.create_session(parse::<SessionCreateParams>(params)?).await?)?,
        method::SESSION_RESUME => json_of(core.resume_session(parse::<SessionResumeParams>(params)?).await?)?,
        method::SESSION_LIST => json_of(core.list_sessions(parse::<SessionListParams>(params)?))?,
        method::SESSION_PROMPT => {
            core.prompt(parse::<SessionPromptParams>(params)?).await?;
            json_of(OkResult::yes())?
        }
        method::SESSION_INTERRUPT => {
            core.interrupt(&parse::<SessionIdParams>(params)?.session_id).await?;
            json_of(OkResult::yes())?
        }
        method::SESSION_SET_MODEL => {
            core.set_model(parse::<SessionSetModelParams>(params)?).await?;
            json_of(OkResult::yes())?
        }
        method::SESSION_SET_PERMISSION_MODE => {
            core.set_permission_mode(parse::<SessionSetPermissionModeParams>(params)?).await?;
            json_of(OkResult::yes())?
        }
        method::SESSION_RENAME => {
            core.rename_session(parse::<SessionRenameParams>(params)?)?;
            json_of(OkResult::yes())?
        }
        method::SESSION_CLOSE => {
            core.close_session(&parse::<SessionIdParams>(params)?.session_id).await?;
            json_of(OkResult::yes())?
        }
        method::PERMISSION_RESPOND => {
            core.respond_permission(parse::<PermissionRespondParams>(params)?).await?;
            json_of(OkResult::yes())?
        }
        method::QUESTION_RESPOND => {
            core.respond_question(parse::<QuestionRespondParams>(params)?).await?;
            json_of(OkResult::yes())?
        }
        method::MODELS_LIST => {
            let p = parse::<ModelsListParams>(params)?;
            let cli = p.cli.clone();
            let refresh = p.refresh;
            let res = core.list_models(p).await?;
            if !refresh && core.is_models_cache_stale(&cli, MODELS_CACHE_TTL_SECS) {
                let c = core.clone();
                tokio::spawn(async move {
                    c.refresh_models_silent(cli).await;
                });
            }
            json_of(res)?
        }
        method::WORKSPACE_OPEN => json_of(core.open_workspace(parse::<WorkspaceOpenParams>(params)?)?)?,
        method::WORKSPACE_LIST => json_of(core.list_workspaces(parse::<WorkspaceListParams>(params)?))?,
        method::WORKSPACE_UPDATE => json_of(core.update_workspace(parse::<WorkspaceUpdateParams>(params)?)?)?,
        method::WORKSPACE_CLOSE => {
            core.close_workspace(parse::<WorkspaceCloseParams>(params)?).await?;
            json_of(OkResult::yes())?
        }
        method::EVENTS_SUBSCRIBE => {
            let (res, go) = subscribe(core, writer, subscriptions, parse::<SubscribeParams>(params)?)?;
            release = Some(go);
            json_of(res)?
        }
        method::EVENTS_UNSUBSCRIBE => {
            let sid = parse::<SessionIdParams>(params)?.session_id;
            if let Some(h) = subscriptions.lock().unwrap_or_else(|e| e.into_inner()).remove(&sid) {
                h.abort();
            }
            json_of(OkResult::yes())?
        }
        other => return Err(RpcFailure::new(error_code::METHOD_NOT_FOUND, format!("metodo desconhecido: {other}"))),
    };
    Ok(CallOutcome { value, shutdown: false, release })
}

fn subscribe(
    core: &Arc<Core>,
    writer: &Writer,
    subscriptions: &Subscriptions,
    p: SubscribeParams,
) -> Result<(SubscribeResult, oneshot::Sender<()>), RpcFailure> {
    let mut subs = subscriptions.lock().unwrap_or_else(|e| e.into_inner());
    // Uma assinatura que terminou sozinha (lagged ou sessao fechada) nao conta como ativa.
    if subs.get(&p.session_id).is_some_and(|h| h.is_finished()) {
        subs.remove(&p.session_id);
    }
    if subs.contains_key(&p.session_id) {
        return Err(RpcFailure::new(error_code::ALREADY_SUBSCRIBED, format!("esta conexao ja assina a sessao {}", p.session_id)));
    }
    let snap = core.subscribe(&p)?;
    let result = SubscribeResult { replaying: snap.replay.len() as u64, first_seq: snap.first_seq, last_seq: snap.last_seq, truncated: snap.truncated };
    let (go_tx, go_rx) = oneshot::channel();
    let handle = tokio::spawn(forward(writer.clone(), p.session_id.clone(), snap.replay, snap.pending_delta, snap.live, p.from, go_rx));
    subs.insert(p.session_id, handle);
    Ok((result, go_tx))
}

async fn notify<T: Serialize>(writer: &Writer, method: &str, params: T) -> io::Result<()> {
    let params = serde_json::to_value(params).map_err(io::Error::other)?;
    send(writer, &json!({ "jsonrpc": "2.0", "method": method, "params": params })).await
}

async fn notify_event(writer: &Writer, session_id: &str, seq: Option<u64>, event: Event) -> io::Result<()> {
    notify(writer, notification::EVENT, EventNotification { session_id: session_id.to_string(), seq, event }).await
}

/// Entrega o historico e depois os eventos ao vivo de uma sessao a uma conexao, na ordem do `seq`.
/// Espera o sinal `go` (a resposta do `subscribe` ja foi escrita) para nao ultrapassa-la.
async fn forward(
    writer: Writer,
    session_id: String,
    replay: Vec<Logged>,
    pending_delta: Option<Event>,
    mut live: tokio::sync::broadcast::Receiver<Broadcast>,
    from: u64,
    go: oneshot::Receiver<()>,
) {
    if go.await.is_err() {
        return;
    }
    let mut last = from;
    for l in replay {
        if notify_event(&writer, &session_id, Some(l.seq), l.event).await.is_err() {
            return;
        }
        last = l.seq;
    }
    if let Some(delta) = pending_delta
        && notify_event(&writer, &session_id, None, delta).await.is_err()
    {
        return;
    }
    loop {
        match live.recv().await {
            Ok(Broadcast::Event { seq: Some(seq), event }) => {
                if seq <= last {
                    continue; // ja entregue pelo historico
                }
                last = seq;
                if notify_event(&writer, &session_id, Some(seq), event).await.is_err() {
                    return;
                }
            }
            Ok(Broadcast::Event { seq: None, event }) => {
                if notify_event(&writer, &session_id, None, event).await.is_err() {
                    return;
                }
            }
            Ok(Broadcast::Closed) => {
                let _ = notify(&writer, notification::SESSION_CLOSED, SessionClosedNotification { session_id }).await;
                return;
            }
            Err(RecvError::Lagged(_)) => {
                let _ = notify(&writer, notification::EVENTS_LAGGED, EventsLaggedNotification { session_id, last_seq: last }).await;
                return;
            }
            Err(RecvError::Closed) => return,
        }
    }
}
