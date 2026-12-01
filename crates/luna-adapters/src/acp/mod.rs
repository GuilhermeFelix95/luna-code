//! Adaptador ACP (Agent Client Protocol v1: JSON-RPC 2.0 por linhas sobre stdio). Serve para qualquer
//! CLI que fale ACP (`opencode acp`, `gemini --acp`). O cliente nao anuncia capacidades de arquivo
//! nem de terminal: o proprio agente executa suas ferramentas.
//!
//! Este modulo so faz a E/S. Toda a traducao esta em [`translate::Translator`] (sem E/S, testavel).

mod translate;

pub use translate::{PermissionReply, RequestOutcome, Translator};

use crate::{process::resolve_command, record::Recorder, rpc::Rpc, Adapter, Error, Result};
use luna_protocol::{
    jsonrpc::{classify, id_key, Incoming},
    Decision, Event, State,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout, Command},
    sync::mpsc,
};

/// Limite de espera por um turno inteiro (a CLI so responde ao `session/prompt` quando termina).
const TURN_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct AcpOptions {
    /// Nome no contrato do Luna (ex.: "opencode").
    pub cli: String,
    /// Executavel (ex.: "opencode"); resolvido no PATH, inclusive atalhos `.cmd` do npm no Windows.
    pub command: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Grava as linhas trocadas com a CLI neste arquivo (para criar fixtures; ver `Recorder`).
    pub record_to: Option<PathBuf>,
}

impl AcpOptions {
    pub fn opencode(cwd: impl Into<PathBuf>) -> Self {
        Self { cli: "opencode".into(), command: "opencode".into(), args: vec!["acp".into()], cwd: cwd.into(), record_to: None }
    }

    pub fn gemini(cwd: impl Into<PathBuf>) -> Self {
        Self { cli: "gemini".into(), command: "gemini".into(), args: vec!["--acp".into()], cwd: cwd.into(), record_to: None }
    }
}

pub struct AcpAdapter {
    opts: AcpOptions,
    rpc: Arc<Rpc>,
    translator: Arc<Mutex<Translator>>,
    tx: mpsc::Sender<Event>,
    child: Child,
    session_id: Option<String>,
    capabilities: Value,
    initialized: bool,
}

fn lock(t: &Mutex<Translator>) -> std::sync::MutexGuard<'_, Translator> {
    t.lock().unwrap_or_else(|e| e.into_inner())
}

async fn emit(tx: &mpsc::Sender<Event>, events: Vec<Event>) {
    for ev in events {
        let _ = tx.send(ev).await;
    }
}

impl AcpAdapter {
    /// Lanca a CLI. Deve ser chamado dentro de um runtime tokio. Devolve o adaptador e o canal de eventos.
    pub fn spawn(opts: AcpOptions) -> Result<(Self, mpsc::Receiver<Event>)> {
        let program = resolve_command(&opts.command);
        let mut child = Command::new(&program)
            .args(&opts.args)
            .current_dir(&opts.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| Error::Spawn { command: program.display().to_string(), source })?;
        let stdin = child.stdin.take().ok_or_else(|| Error::Protocol("sem stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Protocol("sem stdout".into()))?;
        let stderr = child.stderr.take().ok_or_else(|| Error::Protocol("sem stderr".into()))?;

        let recorder = opts.record_to.as_deref().map(Recorder::create).transpose()?.map(Arc::new);
        let (tx, rx) = mpsc::channel(1024);
        let rpc = Arc::new(Rpc::new(stdin, recorder.clone()));
        let translator = Arc::new(Mutex::new(Translator::new(&opts.cli)));

        tokio::spawn(read_loop(stdout, rpc.clone(), translator.clone(), tx.clone(), recorder));
        tokio::spawn(stderr_loop(stderr, opts.cli.clone(), tx.clone()));
        Ok((Self { opts, rpc, translator, tx, child, session_id: None, capabilities: Value::Null, initialized: false }, rx))
    }

    async fn initialize(&mut self) -> Result<()> {
        if self.initialized {
            return Ok(());
        }
        let r = self
            .rpc
            .request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": { "name": "luna", "title": "Luna Code", "version": env!("CARGO_PKG_VERSION") }
                }),
                HANDSHAKE_TIMEOUT,
            )
            .await?;
        self.capabilities = r["agentCapabilities"].clone();
        self.initialized = true;
        Ok(())
    }

    async fn announce(&mut self, id: &str) -> String {
        self.session_id = Some(id.to_string());
        let ev = Event::SessionStarted { cli: self.opts.cli.clone(), session_ref: id.to_string(), cwd: self.opts.cwd.display().to_string() };
        emit(&self.tx, vec![ev]).await;
        id.to_string()
    }

    fn session(&self) -> Result<String> {
        self.session_id.clone().ok_or_else(|| Error::State("sessao nao iniciada".into()))
    }

    fn cwd_str(&self) -> String {
        self.opts.cwd.display().to_string()
    }
}

impl Adapter for AcpAdapter {
    async fn start(&mut self) -> Result<String> {
        self.initialize().await?;
        let r = self.rpc.request("session/new", json!({ "cwd": self.cwd_str(), "mcpServers": [] }), HANDSHAKE_TIMEOUT).await?;
        let id = r["sessionId"].as_str().ok_or_else(|| Error::Protocol(format!("session/new sem sessionId: {r}")))?.to_string();
        Ok(self.announce(&id).await)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        self.initialize().await?;
        let params = json!({ "sessionId": session_ref, "cwd": self.cwd_str(), "mcpServers": [] });
        // Prefere `session/resume` (sem repetir o historico); senao `session/load` (o agente reenvia o historico).
        if !self.capabilities["sessionCapabilities"]["resume"].is_null() {
            self.rpc.request("session/resume", params, HANDSHAKE_TIMEOUT).await?;
        } else if self.capabilities["loadSession"] == true {
            self.rpc.request("session/load", params, HANDSHAKE_TIMEOUT).await?;
        } else {
            return Err(Error::Unsupported(format!("a CLI nao anuncia suporte a retomar sessao (capacidades: {})", self.capabilities)));
        }
        Ok(self.announce(session_ref).await)
    }

    /// Nao bloqueia: `session/prompt` so responde no fim do turno, e a resposta vira `turn_finished`.
    async fn prompt(&mut self, text: &str) -> Result<()> {
        let sid = self.session()?;
        let started = lock(&self.translator).begin_turn();
        emit(&self.tx, started).await;
        let (rpc, translator, tx) = (self.rpc.clone(), self.translator.clone(), self.tx.clone());
        let params = json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] });
        tokio::spawn(async move {
            let response = rpc.request("session/prompt", params, TURN_TIMEOUT).await.map_err(|e| e.to_string());
            let events = lock(&translator).finish_turn(response);
            emit(&tx, events).await;
        });
        Ok(())
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        let reply = lock(&self.translator).respond_permission(id, decision)?;
        self.rpc.reply(&reply.request_id, reply.result).await?;
        if reply.cancel_turn {
            self.interrupt().await?;
        }
        emit(&self.tx, reply.events).await;
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<()> {
        let sid = self.session()?;
        self.rpc.notify("session/cancel", json!({ "sessionId": sid })).await
    }

    async fn close(&mut self) {
        let _ = self.child.kill().await;
    }
}

async fn read_loop(stdout: ChildStdout, rpc: Arc<Rpc>, translator: Arc<Mutex<Translator>>, tx: mpsc::Sender<Event>, recorder: Option<Arc<Recorder>>) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(r) = &recorder {
            r.record_in(&line);
        }
        match classify(&line) {
            Incoming::Response { id, result } => {
                if let Some(waiting) = rpc.pending.lock().await.remove(&id_key(&id)) {
                    let _ = waiting.send(result);
                }
            }
            Incoming::Notification { method, params } => {
                let events = lock(&translator).on_notification(&method, &params);
                emit(&tx, events).await;
            }
            Incoming::Request { id, method, params } => {
                let outcome = lock(&translator).on_request(&id, &method, &params);
                emit(&tx, outcome.events).await;
                if let Some((code, message)) = outcome.error_reply {
                    let _ = rpc.reply_error(&id, code, message).await;
                }
            }
            Incoming::Garbage(l) => {
                let ev = Event::Raw { cli: "acp".into(), payload: json!({ "garbage": l }) };
                emit(&tx, vec![ev]).await;
            }
        }
    }
    // A CLI encerrou: quem espera resposta falha agora (soltar o remetente acorda o `request`), em vez
    // de esperar o timeout. Ex.: config invalida faz o OpenCode sair antes de responder ao `initialize`.
    rpc.pending.lock().await.clear();
    emit(&tx, vec![Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }]).await;
}

async fn stderr_loop(stderr: ChildStderr, cli: String, tx: mpsc::Sender<Event>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        emit(&tx, vec![Event::Raw { cli: cli.clone(), payload: json!({ "stderr": line }) }]).await;
    }
}
