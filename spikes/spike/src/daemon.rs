//! Daemon do spike: hospeda as sessoes das CLIs e fala JSON-RPC por named pipe restrito ao usuario.
//! Fechar um cliente (a "UI") nao encerra as sessoes; um novo cliente reanexa e recebe o historico.

use crate::acp::{AcpAdapter, AcpOptions};
use crate::adapter::Adapter;
use crate::claude::{ClaudeAdapter, ClaudeOptions};
use crate::codex::{CodexAdapter, CodexOptions};
use crate::events::{Decision, Event};
use crate::ipc;
use crate::rpc::{classify, Incoming};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, WriteHalf},
    net::windows::named_pipe::NamedPipeServer,
    sync::{broadcast, mpsc::Receiver, Mutex, Notify},
};

// ---------- adaptador unico (despacho por enum: `async fn` em trait nao e dyn) ----------

pub enum AnyAdapter {
    Claude(ClaudeAdapter),
    Codex(CodexAdapter),
    Acp(AcpAdapter),
}

pub struct BuildOpts {
    pub cli: String,
    pub cwd: String,
    pub approval: String,
    pub sandbox: String,
    pub mode: String,
}

pub async fn build(o: &BuildOpts) -> Result<(AnyAdapter, Receiver<Event>)> {
    match o.cli.as_str() {
        "claude" => {
            let (a, rx) = ClaudeAdapter::new(ClaudeOptions { cwd: o.cwd.clone(), permission_mode: o.mode.clone() });
            Ok((AnyAdapter::Claude(a), rx))
        }
        "codex" => {
            let (a, rx) = CodexAdapter::spawn(CodexOptions { cwd: o.cwd.clone(), approval_policy: o.approval.clone(), sandbox: o.sandbox.clone() }).await?;
            Ok((AnyAdapter::Codex(a), rx))
        }
        name @ ("opencode" | "gemini") => {
            // O npm instala atalhos .cmd no Windows; o produto deve resolver o binario real.
            let (command, args) = if name == "opencode" { ("opencode.cmd", vec!["acp"]) } else { ("gemini.cmd", vec!["--acp"]) };
            let opts = AcpOptions { cli: name.into(), command: command.into(), args: args.into_iter().map(String::from).collect(), cwd: o.cwd.clone() };
            let (a, rx) = AcpAdapter::spawn(opts).await?;
            Ok((AnyAdapter::Acp(a), rx))
        }
        other => bail!("CLI desconhecida: {other}"),
    }
}

impl Adapter for AnyAdapter {
    async fn start(&mut self) -> Result<String> {
        match self {
            Self::Claude(a) => a.start().await,
            Self::Codex(a) => a.start().await,
            Self::Acp(a) => a.start().await,
        }
    }
    async fn resume(&mut self, r: &str) -> Result<String> {
        match self {
            Self::Claude(a) => a.resume(r).await,
            Self::Codex(a) => a.resume(r).await,
            Self::Acp(a) => a.resume(r).await,
        }
    }
    async fn prompt(&mut self, t: &str) -> Result<()> {
        match self {
            Self::Claude(a) => a.prompt(t).await,
            Self::Codex(a) => a.prompt(t).await,
            Self::Acp(a) => a.prompt(t).await,
        }
    }
    async fn respond_permission(&mut self, id: &str, d: Decision) -> Result<()> {
        match self {
            Self::Claude(a) => a.respond_permission(id, d).await,
            Self::Codex(a) => a.respond_permission(id, d).await,
            Self::Acp(a) => a.respond_permission(id, d).await,
        }
    }
    async fn interrupt(&mut self) -> Result<()> {
        match self {
            Self::Claude(a) => a.interrupt().await,
            Self::Codex(a) => a.interrupt().await,
            Self::Acp(a) => a.interrupt().await,
        }
    }
    async fn close(&mut self) {
        match self {
            Self::Claude(a) => a.close().await,
            Self::Codex(a) => a.close().await,
            Self::Acp(a) => a.close().await,
        }
    }
}

// ---------- estado do daemon ----------

struct Session {
    id: String,
    cli: String,
    cwd: String,
    session_ref: String,
    adapter: Mutex<AnyAdapter>,
    /// Historico de eventos (seq, evento) para quem reanexar depois.
    log: Mutex<Vec<(u64, Value)>>,
    tx: broadcast::Sender<(u64, Value)>,
}

impl Session {
    async fn push(&self, ev: Event) {
        let v = serde_json::to_value(&ev).unwrap_or(Value::Null);
        // Mantem o lock durante o envio: quem assina sob o mesmo lock nao perde nem duplica eventos.
        let mut log = self.log.lock().await;
        let seq = log.len() as u64 + 1;
        log.push((seq, v.clone()));
        let _ = self.tx.send((seq, v));
    }
}

struct State {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    next: AtomicU64,
    shutdown: Notify,
}

type Writer = Arc<Mutex<WriteHalf<NamedPipeServer>>>;

async fn write_line(w: &Writer, v: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(v)?;
    line.push(b'\n');
    let mut g = w.lock().await;
    g.write_all(&line).await?;
    g.flush().await?;
    Ok(())
}

pub async fn run(insecure_default_acl: bool) -> Result<()> {
    let name = ipc::pipe_name()?;
    let acl = if insecure_default_acl { None } else { Some(ipc::UserOnlyAcl::new()?) };
    let mut server = ipc::create_server(&name, true, acl.as_ref())
        .map_err(|e| anyhow!("nao consegui criar {name} como primeira instancia (ja existe um daemon?): {e}"))?;
    eprintln!("daemon: pid {} ouvindo em {name} (acl: {})", std::process::id(), if acl.is_some() { "somente o usuario atual" } else { "PADRAO DO WINDOWS (inseguro)" });
    let st = Arc::new(State { sessions: Mutex::default(), next: AtomicU64::new(1), shutdown: Notify::new() });
    loop {
        tokio::select! {
            r = server.connect() => {
                r?;
                let next = ipc::create_server(&name, false, acl.as_ref())?;
                let conn = std::mem::replace(&mut server, next);
                tokio::spawn(handle_conn(conn, st.clone()));
            }
            _ = st.shutdown.notified() => break,
        }
    }
    let sessions: Vec<_> = st.sessions.lock().await.drain().map(|(_, s)| s).collect();
    for s in sessions {
        s.adapter.lock().await.close().await;
    }
    eprintln!("daemon: encerrado");
    Ok(())
}

async fn handle_conn(conn: NamedPipeServer, st: Arc<State>) {
    let (rd, wr) = tokio::io::split(conn);
    let wr: Writer = Arc::new(Mutex::new(wr));
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Incoming::Request { id, method, params } = classify(&line) {
            let msg = match dispatch(&st, &wr, &method, params).await {
                Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
                Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": e.to_string() } }),
            };
            if write_line(&wr, &msg).await.is_err() {
                break;
            }
        }
    }
}

fn param(p: &Value, k: &str) -> Result<String> {
    p[k].as_str().map(str::to_string).ok_or_else(|| anyhow!("parametro obrigatorio ausente: {k}"))
}

fn param_or(p: &Value, k: &str, default: &str) -> String {
    p[k].as_str().unwrap_or(default).to_string()
}

async fn session(st: &State, p: &Value) -> Result<Arc<Session>> {
    let id = param(p, "session_id")?;
    st.sessions.lock().await.get(&id).cloned().ok_or_else(|| anyhow!("sessao desconhecida: {id}"))
}

async fn dispatch(st: &Arc<State>, wr: &Writer, method: &str, p: Value) -> Result<Value> {
    match method {
        "ping" => Ok(json!({ "pong": true, "pid": std::process::id(), "sessions": st.sessions.lock().await.len() })),
        "session.create" | "session.resume" => {
            let o = BuildOpts {
                cli: param(&p, "cli")?,
                cwd: param(&p, "cwd")?,
                approval: param_or(&p, "approval", "on-request"),
                sandbox: param_or(&p, "sandbox", "workspace-write"),
                mode: param_or(&p, "mode", "default"),
            };
            let (mut ad, mut rx) = build(&o).await?;
            let started = if method == "session.resume" { ad.resume(&param(&p, "session_ref")?).await } else { ad.start().await };
            let session_ref = match started {
                Ok(r) => r,
                Err(e) => {
                    ad.close().await;
                    return Err(e);
                }
            };
            let id = format!("s{}", st.next.fetch_add(1, Ordering::SeqCst));
            let (tx, _) = broadcast::channel(4096);
            let s = Arc::new(Session { id: id.clone(), cli: o.cli, cwd: o.cwd, session_ref: session_ref.clone(), adapter: Mutex::new(ad), log: Mutex::default(), tx });
            st.sessions.lock().await.insert(id.clone(), s.clone());
            tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    s.push(ev).await;
                }
            });
            Ok(json!({ "session_id": id, "session_ref": session_ref }))
        }
        "session.list" => {
            let mut out = vec![];
            for s in st.sessions.lock().await.values() {
                out.push(json!({ "session_id": s.id, "cli": s.cli, "cwd": s.cwd, "session_ref": s.session_ref, "events": s.log.lock().await.len() }));
            }
            Ok(json!(out))
        }
        "session.prompt" => {
            let s = session(st, &p).await?;
            s.adapter.lock().await.prompt(&param(&p, "text")?).await?;
            Ok(json!({ "ok": true }))
        }
        "session.interrupt" => {
            session(st, &p).await?.adapter.lock().await.interrupt().await?;
            Ok(json!({ "ok": true }))
        }
        "permission.respond" => {
            let d = match param(&p, "decision")?.as_str() {
                "approve" => Decision::Approve,
                "approve_session" => Decision::ApproveForSession,
                "deny" => Decision::Deny,
                "cancel" => Decision::Cancel,
                o => bail!("decisao invalida: {o}"),
            };
            session(st, &p).await?.adapter.lock().await.respond_permission(&param(&p, "id")?, d).await?;
            Ok(json!({ "ok": true }))
        }
        "session.close" => {
            let s = session(st, &p).await?;
            st.sessions.lock().await.remove(&s.id);
            s.adapter.lock().await.close().await;
            Ok(json!({ "ok": true }))
        }
        "events.subscribe" => {
            let s = session(st, &p).await?;
            let from = p["from"].as_u64().unwrap_or(0);
            let (snapshot, mut live) = {
                let log = s.log.lock().await;
                (log.iter().filter(|(seq, _)| *seq > from).cloned().collect::<Vec<_>>(), s.tx.subscribe())
            };
            let replayed = snapshot.len();
            let (wr, sid) = (wr.clone(), s.id.clone());
            tokio::spawn(async move {
                let mut last = from;
                for (seq, ev) in snapshot {
                    last = seq;
                    if write_line(&wr, &json!({ "jsonrpc": "2.0", "method": "event", "params": { "session_id": sid, "seq": seq, "event": ev } })).await.is_err() {
                        return;
                    }
                }
                while let Ok((seq, ev)) = live.recv().await {
                    if seq <= last {
                        continue;
                    }
                    last = seq;
                    if write_line(&wr, &json!({ "jsonrpc": "2.0", "method": "event", "params": { "session_id": sid, "seq": seq, "event": ev } })).await.is_err() {
                        return;
                    }
                }
            });
            Ok(json!({ "ok": true, "replaying": replayed }))
        }
        "daemon.shutdown" => {
            st.shutdown.notify_one();
            Ok(json!({ "ok": true }))
        }
        other => bail!("metodo desconhecido: {other}"),
    }
}
