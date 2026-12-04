//! Adaptador ACP (Agent Client Protocol v1: JSON-RPC 2.0 por linhas sobre stdio). Serve para qualquer
//! CLI que fale ACP (`opencode acp`, `agy acp`). O cliente nao anuncia capacidades de arquivo
//! nem de terminal: o proprio agente executa suas ferramentas.
//!
//! Este modulo so faz a E/S. Toda a traducao esta em [`translate::Translator`] (sem E/S, testavel).

mod translate;

pub use translate::{PermissionReply, RequestOutcome, Translator};

use crate::{process::{command, resolve_command}, record::Recorder, rpc::Rpc, Adapter, Error, Result};
use luna_protocol::{
    api::ModelInfo,
    jsonrpc::{classify, id_key, Incoming},
    Decision, Event, State,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout},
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
    /// Modelo desejado (valor de `configOptions` com `category == "model"`); `None` mantem o padrao da CLI.
    pub model: Option<String>,
    /// Nivel de raciocinio (valor de `configOptions` com `category == "thought_level"`); `None` mantem o padrao.
    pub effort: Option<String>,
    /// Modo de permissao (`"ask"` ou `"allow_all"`).
    pub permission_mode: Option<String>,
    /// Variaveis de ambiente extras injetadas no processo da CLI.
    pub env: Vec<(String, String)>,
}

impl AcpOptions {
    pub fn opencode(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cli: "opencode".into(),
            command: "opencode".into(),
            args: vec!["acp".into()],
            cwd: cwd.into(),
            record_to: None,
            model: None,
            effort: None,
            permission_mode: None,
            env: Vec::new(),
        }
    }

    /// Antigravity (`agy acp`, ACP v1). Login por `agy acp --login`, feito pela propria CLI.
    pub fn antigravity(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cli: "antigravity".into(),
            command: "agy".into(),
            args: vec!["acp".into()],
            cwd: cwd.into(),
            record_to: None,
            model: None,
            effort: None,
            permission_mode: None,
            env: Vec::new(),
        }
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
    last_config: Option<Value>,
    allow_all: Arc<AtomicBool>,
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
        let mut cmd = command(&program);
        cmd.args(&opts.args)
            .current_dir(&opts.cwd)
            .envs(opts.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn()
            .map_err(|source| Error::Spawn { command: program.display().to_string(), source })?;
        let stdin = child.stdin.take().ok_or_else(|| Error::Protocol("sem stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Protocol("sem stdout".into()))?;
        let stderr = child.stderr.take().ok_or_else(|| Error::Protocol("sem stderr".into()))?;

        let recorder = opts.record_to.as_deref().map(Recorder::create).transpose()?.map(Arc::new);
        let (tx, rx) = mpsc::channel(1024);
        let rpc = Arc::new(Rpc::new(stdin, recorder.clone()));
        let translator = Arc::new(Mutex::new(Translator::new(&opts.cli)));
        let allow_all = Arc::new(AtomicBool::new(opts.permission_mode.as_deref() == Some("allow_all")));

        tokio::spawn(read_loop(stdout, rpc.clone(), translator.clone(), tx.clone(), recorder, allow_all.clone()));
        tokio::spawn(stderr_loop(stderr, opts.cli.clone(), tx.clone()));
        Ok((Self { opts, rpc, translator, tx, child, session_id: None, capabilities: Value::Null, last_config: None, allow_all, initialized: false }, rx))
    }

    /// Consulta os modelos da CLI em uma sessao efemera (`session/new`) e encerra o processo em seguida.
    pub async fn probe_models(opts: AcpOptions) -> Result<Vec<ModelInfo>> {
        let cli = opts.cli.clone();
        let (mut adapter, _rx) = Self::spawn(opts)?;
        let res = async {
            adapter.initialize().await?;
            let r = adapter
                .rpc
                .request("session/new", json!({ "cwd": adapter.cwd_str(), "mcpServers": [] }), HANDSHAKE_TIMEOUT)
                .await
                .map_err(|e| classify_acp_error(&cli, e, false))?;
            Translator::models_from_session_new(&r)
        }
        .await;
        adapter.close().await;
        res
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
            .await
            .map_err(|e| classify_acp_error(&self.opts.cli, e, false))?;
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
        let mut r = self
            .rpc
            .request("session/new", json!({ "cwd": self.cwd_str(), "mcpServers": [] }), HANDSHAKE_TIMEOUT)
            .await
            .map_err(|e| classify_acp_error(&self.opts.cli, e, false))?;
        let id = r["sessionId"].as_str().ok_or_else(|| Error::Protocol(format!("session/new sem sessionId: {r}")))?.to_string();
        if let Some(wanted) = self.opts.model.clone()
            && let Some((method, params)) = Translator::model_request(&r, &id, &wanted)?
        {
            let updated = self.rpc.request(method, params, HANDSHAKE_TIMEOUT).await?;
            if updated.get("configOptions").is_some() {
                r = updated;
            }
        }
        if let Some(wanted) = self.opts.effort.clone()
            && let Some((method, params)) = Translator::effort_request(&r, &id, &wanted)?
        {
            let updated = self.rpc.request(method, params, HANDSHAKE_TIMEOUT).await?;
            if updated.get("configOptions").is_some() {
                r = updated;
            }
        }
        if let Some(mode) = self.opts.permission_mode.clone()
            && let Some((method, params)) = Translator::mode_request(&r, &id, &mode)?
        {
            let updated = self.rpc.request(method, params, HANDSHAKE_TIMEOUT).await?;
            if updated.get("configOptions").is_some() {
                r = updated;
            }
        }
        self.last_config = Some(r);
        Ok(self.announce(&id).await)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        self.initialize().await?;
        let params = json!({ "sessionId": session_ref, "cwd": self.cwd_str(), "mcpServers": [] });
        // Prefere `session/resume` (sem repetir o historico); senao `session/load` (o agente reenvia o historico).
        let r = if !self.capabilities["sessionCapabilities"]["resume"].is_null() {
            self.rpc.request("session/resume", params, HANDSHAKE_TIMEOUT).await
        } else if self.capabilities["loadSession"] == true {
            self.rpc.request("session/load", params, HANDSHAKE_TIMEOUT).await
        } else {
            return Err(Error::Unsupported(format!("a CLI nao anuncia suporte a retomar sessao (capacidades: {})", self.capabilities)));
        }
        .map_err(|e| classify_acp_error(&self.opts.cli, e, true))?;
        if r.get("configOptions").is_some() {
            self.last_config = Some(r);
        }
        Ok(self.announce(session_ref).await)
    }

    async fn set_model(&mut self, model: &str, effort: Option<&str>) -> Result<()> {
        let sid = self.session()?;
        let mut r = self
            .last_config
            .clone()
            .ok_or_else(|| Error::State("a sessao ACP nao informou configOptions para trocar modelo".into()))?;
        if let Some((method, params)) = Translator::model_request(&r, &sid, model)? {
            let updated = self.rpc.request(method, params, HANDSHAKE_TIMEOUT).await?;
            if updated.get("configOptions").is_some() {
                r = updated;
            }
        }
        if let Some(eff) = effort
            && let Some((method, params)) = Translator::effort_request(&r, &sid, eff)?
        {
            let updated = self.rpc.request(method, params, HANDSHAKE_TIMEOUT).await?;
            if updated.get("configOptions").is_some() {
                r = updated;
            }
        }
        self.last_config = Some(r);
        Ok(())
    }

    async fn set_permission_mode(&mut self, mode: &str) -> Result<()> {
        let sid = self.session()?;
        let is_allow_all = match mode {
            "ask" => false,
            "allow_all" => true,
            other => return Err(Error::Unsupported(format!("modo de permissao invalido: {other}"))),
        };
        if let Some(mut r) = self.last_config.clone()
            && let Some((method, params)) = Translator::mode_request(&r, &sid, mode)?
        {
            let updated = self.rpc.request(method, params, HANDSHAKE_TIMEOUT).await?;
            if updated.get("configOptions").is_some() {
                r = updated;
            }
            self.last_config = Some(r);
        }
        self.allow_all.store(is_allow_all, Ordering::Relaxed);
        self.opts.permission_mode = Some(mode.to_string());
        Ok(())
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

async fn read_loop(
    stdout: ChildStdout,
    rpc: Arc<Rpc>,
    translator: Arc<Mutex<Translator>>,
    tx: mpsc::Sender<Event>,
    recorder: Option<Arc<Recorder>>,
    allow_all: Arc<AtomicBool>,
) {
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
                if method == "session/request_permission" && allow_all.load(Ordering::Relaxed) {
                    let key = id_key(&id);
                    let reply = {
                        let mut t = lock(&translator);
                        let _ = t.on_request(&id, &method, &params);
                        t.respond_permission(&key, Decision::Approve)
                    };
                    if let Ok(r) = reply {
                        let _ = rpc.reply(&r.request_id, r.result).await;
                    }
                    continue;
                }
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
    rpc.close().await;
    emit(&tx, vec![Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }]).await;
}

async fn stderr_loop(stderr: ChildStderr, cli: String, tx: mpsc::Sender<Event>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        emit(&tx, vec![Event::Raw { cli: cli.clone(), payload: json!({ "stderr": line }) }]).await;
    }
}

fn auth_hint(cli: &str) -> String {
    match cli {
        "antigravity" => "agy acp --login".into(),
        "opencode" => "opencode auth login".into(),
        other => format!("{other} login"),
    }
}

fn classify_acp_error(cli: &str, err: Error, during_resume: bool) -> Error {
    if let Error::Protocol(ref msg) = err {
        let lower = msg.to_ascii_lowercase();
        if lower.contains("-32000")
            || lower.contains("not authenticated")
            || lower.contains("unauthenticated")
            || lower.contains("authentication required")
            || lower.contains("unauthorized")
            || lower.contains("auth required")
            || lower.contains("please login")
            || lower.contains("sign in")
        {
            return Error::NotAuthenticated { hint: auth_hint(cli) };
        }
        if during_resume
            && (lower.contains("failed to read session")
                || lower.contains("session not found")
                || lower.contains("unknown session")
                || lower.contains("invalid session")
                || lower.contains("not found"))
        {
            return Error::ResumeRejected(msg.clone());
        }
    }
    err
}
