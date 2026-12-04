//! Servidor JSON-RPC do daemon sobre o `luna-ipc`. Traduz linhas JSON para chamadas do [`Core`] e
//! entrega as respostas e as notificacoes. Requisicoes da mesma conexao rodam de forma concorrente.

use crate::{
    core::{StateChange, MODELS_CACHE_TTL_SECS},
    error::RpcFailure,
    session::{Broadcast, Snapshot},
    Core,
};
use luna_ipc::{framing, Connection, Listener};
use luna_protocol::{
    api::{
        error_code, method, notification, ComputerExecParams, EventNotification, EventsLaggedNotification, HelloParams, HistorySearchParams,
        ModelsListParams, OkResult, PermissionRespondParams, PermissionRuleCreateParams, PermissionRuleDeleteParams,
        PermissionRuleListParams, QuestionRespondParams, SessionChangedNotification, SessionClosedNotification,
        SessionCreateParams, SessionIdParams, SessionListParams, SessionPromptParams, SessionRenameParams,
        SessionResumeParams, SessionSetModelParams, SessionSetPermissionModeParams, SessionTransferParams, SubscribeParams,
        SubscribeResult,
        WorkspaceChangedNotification, WorkspaceCloseParams, WorkspaceListParams, WorkspaceOpenParams, WorkspaceUpdateParams,
    },
    plugins::{
        PluginControlEmitParams, PluginIdParams, PluginInstallParams, PluginLogsParams,
        PluginOpenPaneParams, PluginRunActionParams, PluginRunCommandParams,
        PluginSetEnabledParams,
    },
    jsonrpc::{classify, Incoming},
    Event,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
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

/// Assinatura de uma sessao numa conexao. `ended` e marcado ANTES de o encaminhador escrever `events.lagged` ou
/// `session.closed`: quando o cliente le o aviso, a assinatura ja conta como encerrada, mesmo que a tarefa ainda
/// nao tenha terminado. Assim a reassinatura imediata nao recebe `already_subscribed`.
struct Subscription {
    handle: JoinHandle<()>,
    ended: Arc<AtomicBool>,
}

impl Subscription {
    fn is_over(&self) -> bool {
        self.ended.load(Ordering::SeqCst) || self.handle.is_finished()
    }
}

type Subscriptions = Arc<StdMutex<HashMap<String, Subscription>>>;

struct CallOutcome {
    value: Value,
    shutdown: bool,
    release: Option<oneshot::Sender<()>>,
    start_state: bool,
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
    let state_task: Arc<StdMutex<Option<JoinHandle<()>>>> = Arc::default();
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
                let state_task = state_task.clone();
                tasks.spawn(async move {
                    let (reply, shutdown, release, start_state) = match call(&core, &writer, &subscriptions, &method, params).await {
                        Ok(out) => (response(id, Ok(out.value)), out.shutdown, out.release, out.start_state),
                        Err(e) => (response(id, Err(e)), false, None, false),
                    };
                    let _ = send(&writer, &reply).await;
                    if start_state {
                        let mut g = state_task.lock().unwrap_or_else(|e| e.into_inner());
                        if g.is_none() {
                            *g = Some(spawn_state_forwarder(core.clone(), writer.clone()));
                        }
                    }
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
    if let Some(h) = state_task.lock().unwrap_or_else(|e| e.into_inner()).take() {
        h.abort();
    }
    let drained: Vec<JoinHandle<()>> = subscriptions.lock().unwrap_or_else(|e| e.into_inner()).drain().map(|(_, s)| s.handle).collect();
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
    let mut start_state = false;
    let value = match name {
        method::HELLO => json_of(core.hello(parse::<HelloParams>(params)?)?)?,
        method::STATE_SUBSCRIBE => {
            start_state = true;
            json_of(OkResult::yes())?
        }
        method::SHUTDOWN => return Ok(CallOutcome { value: json_of(OkResult::yes())?, shutdown: true, release: None, start_state: false }),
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
        method::SESSION_CLEAR => json_of(core.clear_session(&parse::<SessionIdParams>(params)?.session_id).await?)?,
        method::SESSION_TRANSFER => json_of(core.transfer_session(parse::<SessionTransferParams>(params)?).await?)?,
        method::COMPUTER_EXEC => json_of(core.exec_computer(parse::<ComputerExecParams>(params)?).await?)?,
        method::PLUGIN_LIST => json_of(core.list_plugins())?,
        method::PLUGIN_RELOAD => json_of(core.reload_plugins())?,
        method::PLUGIN_INSTALL => json_of(core.install_plugin(parse::<PluginInstallParams>(params)?).await?)?,
        method::PLUGIN_REMOVE => {
            core.remove_plugin(parse::<PluginIdParams>(params)?)?;
            json_of(OkResult::yes())?
        }
        method::PLUGIN_SET_ENABLED => json_of(core.set_plugin_enabled(parse::<PluginSetEnabledParams>(params)?)?)?,
        method::PLUGIN_RUN_ACTION => json_of(core.run_plugin_action(parse::<PluginRunActionParams>(params)?).await?)?,
        method::PLUGIN_OPEN_PANE => json_of(core.open_plugin_pane(parse::<PluginOpenPaneParams>(params)?)?)?,
        method::PLUGIN_RUN_COMMAND => json_of(core.run_plugin_command(parse::<PluginRunCommandParams>(params)?).await?)?,
        method::PLUGIN_CONTROL_EMIT => {
            core.emit_plugin_control(parse::<PluginControlEmitParams>(params)?);
            json_of(OkResult::yes())?
        }
        method::PLUGIN_LOGS => json_of(core.list_plugin_logs(parse::<PluginLogsParams>(params).unwrap_or_default()))?,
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
        method::HISTORY_SEARCH => json_of(core.search_history(parse::<HistorySearchParams>(params)?)?)?,
        method::PERMISSION_RULE_LIST => json_of(core.list_permission_rules(parse::<PermissionRuleListParams>(params)?)?)?,
        method::PERMISSION_RULE_CREATE => json_of(core.create_permission_rule(parse::<PermissionRuleCreateParams>(params)?)?)?,
        method::PERMISSION_RULE_DELETE => {
            core.delete_permission_rule(parse::<PermissionRuleDeleteParams>(params)?)?;
            json_of(OkResult::yes())?
        }
        method::EVENTS_SUBSCRIBE => {
            let (res, go) = subscribe(core, writer, subscriptions, parse::<SubscribeParams>(params)?)?;
            release = Some(go);
            json_of(res)?
        }
        method::EVENTS_UNSUBSCRIBE => {
            let sid = parse::<SessionIdParams>(params)?.session_id;
            if let Some(s) = subscriptions.lock().unwrap_or_else(|e| e.into_inner()).remove(&sid) {
                s.handle.abort();
            }
            json_of(OkResult::yes())?
        }
        other => return Err(RpcFailure::new(error_code::METHOD_NOT_FOUND, format!("metodo desconhecido: {other}"))),
    };
    Ok(CallOutcome { value, shutdown: false, release, start_state })
}

fn spawn_state_forwarder(core: Arc<Core>, writer: Writer) -> JoinHandle<()> {
    let mut rx = core.subscribe_state();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(StateChange::Workspace { kind, workspace_id }) => {
                    let note = json!({
                        "jsonrpc": "2.0",
                        "method": notification::WORKSPACE_CHANGED,
                        "params": WorkspaceChangedNotification { kind: kind.to_string(), workspace_id }
                    });
                    if send(&writer, &note).await.is_err() {
                        break;
                    }
                }
                Ok(StateChange::Session { kind, session_id, workspace_id }) => {
                    let note = json!({
                        "jsonrpc": "2.0",
                        "method": notification::SESSION_CHANGED,
                        "params": SessionChangedNotification { kind: kind.to_string(), session_id, workspace_id }
                    });
                    if send(&writer, &note).await.is_err() {
                        break;
                    }
                }
                Ok(StateChange::ComputerControl { active }) => {
                    let note = json!({
                        "jsonrpc": "2.0",
                        "method": notification::COMPUTER_CONTROL,
                        "params": luna_protocol::api::ComputerControlNotification { active }
                    });
                    if send(&writer, &note).await.is_err() {
                        break;
                    }
                }
                Ok(StateChange::PluginOutput(payload)) => {
                    let note = json!({
                        "jsonrpc": "2.0",
                        "method": notification::PLUGIN_OUTPUT,
                        "params": payload
                    });
                    if send(&writer, &note).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

fn subscribe(
    core: &Arc<Core>,
    writer: &Writer,
    subscriptions: &Subscriptions,
    p: SubscribeParams,
) -> Result<(SubscribeResult, oneshot::Sender<()>), RpcFailure> {
    let mut subs = subscriptions.lock().unwrap_or_else(|e| e.into_inner());
    // Uma assinatura que ja terminou sozinha (lagged ou sessao fechada) nao conta como ativa.
    if subs.get(&p.session_id).is_some_and(Subscription::is_over) {
        subs.remove(&p.session_id);
    }
    if subs.contains_key(&p.session_id) {
        return Err(RpcFailure::new(error_code::ALREADY_SUBSCRIBED, format!("esta conexao ja assina a sessao {}", p.session_id)));
    }
    let snap = core.subscribe(&p)?;
    let result = SubscribeResult { replaying: snap.replay.len() as u64, first_seq: snap.first_seq, last_seq: snap.last_seq, truncated: snap.truncated };
    let (go_tx, go_rx) = oneshot::channel();
    let ended = Arc::new(AtomicBool::new(false));
    let handle = tokio::spawn(forward(writer.clone(), p.session_id.clone(), snap, p.from, go_rx, ended.clone()));
    subs.insert(p.session_id, Subscription { handle, ended });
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
async fn forward(writer: Writer, session_id: String, snap: Snapshot, from: u64, go: oneshot::Receiver<()>, ended: Arc<AtomicBool>) {
    let Snapshot { replay, pending_delta, mut live, .. } = snap;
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
            Ok(Broadcast::Cleared) => {
                // `session.clear` reinicia `next_seq = 1` na mesma sessão: zera `last`
                // para não descartar os eventos novos com `seq <= last`.
                last = 0;
            }
            Ok(Broadcast::Closed) => {
                ended.store(true, Ordering::SeqCst);
                let _ = notify(&writer, notification::SESSION_CLOSED, SessionClosedNotification { session_id }).await;
                return;
            }
            Err(RecvError::Lagged(_)) => {
                ended.store(true, Ordering::SeqCst);
                let _ = notify(&writer, notification::EVENTS_LAGGED, EventsLaggedNotification { session_id, last_seq: last }).await;
                return;
            }
            Err(RecvError::Closed) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_ipc::{framing::MAX_LINE_BYTES, Endpoint, Listener};
    use luna_protocol::State;
    use std::time::Duration;
    use tokio::{io::BufReader, sync::broadcast};

    /// Encaminhador que nasce atrasado: o canal ao vivo ja estourou (3 eventos com capacidade 1), entao o primeiro
    /// `recv` vira `Lagged`. Ao ler o `events.lagged` no cliente, a assinatura tem de contar como encerrada, mesmo que
    /// a tarefa ainda nao tenha terminado. E isso que impede a reassinatura imediata de receber `already_subscribed`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn lagged_marca_a_assinatura_antes_de_avisar() {
        let endpoint = Endpoint::with_suffix(&format!("srvlag{}", std::process::id())).unwrap();
        let mut listener = Listener::bind(&endpoint).unwrap();
        let (client, server) = tokio::time::timeout(Duration::from_secs(10), async {
            let (c, s) = tokio::join!(luna_ipc::connect(&endpoint), listener.accept());
            (c.unwrap(), s.unwrap())
        })
        .await
        .expect("conexao local nao estabelecida");
        let (_, write) = tokio::io::split(server);
        let writer: Writer = Arc::new(Mutex::new(write));

        let (tx, rx) = broadcast::channel::<Broadcast>(1);
        for seq in 1..=3u64 {
            let _ = tx.send(Broadcast::Event { seq: Some(seq), event: Event::Status { state: State::Idle, detail: None } });
        }
        let snap = Snapshot { replay: vec![], pending_delta: None, first_seq: 1, last_seq: 3, truncated: false, live: rx };
        let (go_tx, go_rx) = oneshot::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let handle = tokio::spawn(forward(writer, "s1".into(), snap, 0, go_rx, ended.clone()));
        let sub = Subscription { handle, ended };
        go_tx.send(()).unwrap();

        let mut reader = BufReader::new(tokio::io::split(client).0);
        let linha = tokio::time::timeout(Duration::from_secs(10), framing::read_line(&mut reader, MAX_LINE_BYTES))
            .await
            .expect("events.lagged nao chegou")
            .unwrap()
            .unwrap();
        assert!(linha.contains("events.lagged"), "{linha}");
        // Checa o sinal e nao `is_over()`: a tarefa pode ja ter terminado e mascarar a falta do `store`.
        assert!(sub.ended.load(Ordering::SeqCst), "o sinal de encerramento tem de estar marcado antes de `events.lagged` ser escrito");
    }
}
