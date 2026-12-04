//! Adaptador do Codex: lanca `codex app-server` (JSON-RPC 2.0 por linhas sobre stdio) e traduz
//! para o contrato do Luna.
//!
//! Este modulo so faz a E/S. Toda a traducao esta em [`translate::Translator`] (sem E/S, testavel).

mod translate;

pub use translate::{PermKind, PermissionReply, RequestOutcome, Translator};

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
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout},
    sync::mpsc,
};

const CLI: &str = "codex";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct CodexOptions {
    /// Executavel (ex.: "codex"); resolvido no PATH, inclusive atalhos `.cmd` do npm no Windows.
    pub command: String,
    pub cwd: PathBuf,
    /// `untrusted` | `on-request` | `never`
    pub approval_policy: String,
    /// `read-only` | `workspace-write` | `danger-full-access`
    pub sandbox: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Grava as linhas trocadas com a CLI neste arquivo (para criar fixtures; ver `Recorder`).
    pub record_to: Option<PathBuf>,
    /// Variaveis de ambiente extras injetadas no processo da CLI.
    pub env: Vec<(String, String)>,
}

impl CodexOptions {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            command: CLI.into(),
            cwd: cwd.into(),
            approval_policy: "on-request".into(),
            sandbox: "workspace-write".into(),
            model: None,
            effort: None,
            record_to: None,
            env: Vec::new(),
        }
    }
}

pub struct CodexAdapter {
    opts: CodexOptions,
    rpc: Arc<Rpc>,
    translator: Arc<Mutex<Translator>>,
    tx: mpsc::Sender<Event>,
    child: Child,
    thread_id: Option<String>,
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

impl CodexAdapter {
    /// Lanca `codex app-server`. Deve ser chamado dentro de um runtime tokio.
    pub fn spawn(opts: CodexOptions) -> Result<(Self, mpsc::Receiver<Event>)> {
        let program = resolve_command(&opts.command);
        let mut cmd = command(&program);
        cmd.arg("app-server")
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
        let translator = Arc::new(Mutex::new(Translator::new()));

        let cwd = opts.cwd.display().to_string();
        tokio::spawn(read_loop(stdout, rpc.clone(), translator.clone(), tx.clone(), recorder, cwd));
        tokio::spawn(stderr_loop(stderr, tx.clone()));
        Ok((Self { opts, rpc, translator, tx, child, thread_id: None, initialized: false }, rx))
    }

    /// Consulta os modelos via `model/list` do `codex app-server` e encerra o processo em seguida.
    pub async fn probe_models(opts: CodexOptions) -> Result<Vec<ModelInfo>> {
        let (mut adapter, _rx) = Self::spawn(opts)?;
        let res = async {
            adapter.initialize().await?;
            let mut models = vec![];
            let mut cursor: Option<String> = None;
            loop {
                let params = match &cursor {
                    Some(c) => json!({ "cursor": c }),
                    None => json!({}),
                };
                let r = adapter.rpc.request("model/list", params, HANDSHAKE_TIMEOUT).await?;
                models.extend(Translator::models_from_list(&r)?);
                match r["nextCursor"].as_str() {
                    Some(next) if !next.is_empty() => cursor = Some(next.to_string()),
                    _ => break,
                }
            }
            Ok(models)
        }
        .await;
        adapter.close().await;
        res
    }

    async fn initialize(&mut self) -> Result<()> {
        if self.initialized {
            return Ok(());
        }
        self.rpc
            .request(
                "initialize",
                json!({ "clientInfo": { "name": "luna", "title": "Luna Code", "version": env!("CARGO_PKG_VERSION") } }),
                HANDSHAKE_TIMEOUT,
            )
            .await?;
        self.rpc.notify("initialized", json!({})).await?;
        self.initialized = true;
        Ok(())
    }

    async fn session_started(&mut self, r: &Value) -> Result<String> {
        let id = r["thread"]["id"]
            .as_str()
            .ok_or_else(|| Error::Protocol(format!("resposta sem thread.id: {r}")))?
            .to_string();
        self.thread_id = Some(id.clone());
        emit(
            &self.tx,
            vec![Event::SessionStarted { cli: CLI.into(), session_ref: id.clone(), cwd: self.cwd_str() }],
        )
        .await;
        Ok(id)
    }

    /// Lista as skills da pasta da sessao em segundo plano (nao bloqueia o inicio da sessao).
    fn spawn_skills_refresh(&self) {
        tokio::spawn(refresh_skills(self.rpc.clone(), self.translator.clone(), self.tx.clone(), self.cwd_str()));
    }

    fn thread_id(&self) -> Result<&str> {
        self.thread_id.as_deref().ok_or_else(|| Error::State("sessao nao iniciada".into()))
    }

    fn cwd_str(&self) -> String {
        self.opts.cwd.display().to_string()
    }
}

impl Adapter for CodexAdapter {
    async fn start(&mut self) -> Result<String> {
        self.initialize().await?;
        let mut params = json!({
            "cwd": self.cwd_str(),
            "approvalPolicy": self.opts.approval_policy,
            "sandbox": self.opts.sandbox
        });
        if let Some(m) = &self.opts.model {
            params["model"] = json!(m);
        }
        let r = self.rpc.request("thread/start", params, HANDSHAKE_TIMEOUT).await?;
        let id = self.session_started(&r).await?;
        self.spawn_skills_refresh();
        Ok(id)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        self.initialize().await?;
        let r = self
            .rpc
            .request(
                "thread/resume",
                json!({
                    "threadId": session_ref,
                    "cwd": self.cwd_str(),
                    "approvalPolicy": self.opts.approval_policy,
                    "sandbox": self.opts.sandbox
                }),
                HANDSHAKE_TIMEOUT,
            )
            .await?;
        let id = self.session_started(&r).await?;
        self.spawn_skills_refresh();
        Ok(id)
    }

    async fn prompt(&mut self, text: &str) -> Result<()> {
        let thread_id = self.thread_id()?.to_string();
        let trimmed = text.trim();
        if trimmed == "/compact" || trimmed.starts_with("/compact ") {
            let mut params = json!({ "threadId": thread_id });
            let instr = trimmed.strip_prefix("/compact").unwrap_or("").trim();
            if !instr.is_empty() {
                params["instructions"] = json!(instr);
            }
            self.rpc.request("thread/compact/start", params, HANDSHAKE_TIMEOUT).await?;
            return Ok(());
        }
        let input = lock(&self.translator).user_input(text);
        let mut params = json!({
            "threadId": thread_id,
            "input": input,
            "approvalPolicy": self.opts.approval_policy,
        });
        if let Some(m) = &self.opts.model {
            params["model"] = json!(m);
        }
        if let Some(e) = &self.opts.effort {
            params["effort"] = json!(e);
        }
        self.rpc.request("turn/start", params, HANDSHAKE_TIMEOUT).await?;
        Ok(())
    }

    async fn set_model(&mut self, model: &str, effort: Option<&str>) -> Result<()> {
        self.opts.model = Some(model.to_string());
        self.opts.effort = effort.map(str::to_string);
        Ok(())
    }

    async fn set_permission_mode(&mut self, mode: &str) -> Result<()> {
        (self.opts.approval_policy, self.opts.sandbox) = match mode {
            "ask" => ("on-request".into(), "workspace-write".into()),
            "allow_all" => ("never".into(), "danger-full-access".into()),
            other => return Err(Error::Unsupported(format!("modo de permissao invalido: {other}"))),
        };
        Ok(())
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        let reply = lock(&self.translator).respond_permission(id, decision)?;
        self.rpc.reply(&reply.request_id, reply.result).await?;
        emit(&self.tx, reply.events).await;
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<()> {
        let thread_id = self.thread_id()?.to_string();
        let turn_id = lock(&self.translator)
            .current_turn()
            .map(str::to_string)
            .ok_or_else(|| Error::State("nenhum turno em andamento".into()))?;
        self.rpc
            .request("turn/interrupt", json!({ "threadId": thread_id, "turnId": turn_id }), HANDSHAKE_TIMEOUT)
            .await?;
        Ok(())
    }

    async fn close(&mut self) {
        let _ = self.child.kill().await;
    }
}

/// Pede `skills/list` da pasta e emite `commands_available`. Se o app-server recusar (versao sem o metodo,
/// erro transitorio), so nao emite: a sessao segue sem lista e sem erro.
async fn refresh_skills(rpc: Arc<Rpc>, translator: Arc<Mutex<Translator>>, tx: mpsc::Sender<Event>, cwd: String) {
    let Ok(result) = rpc.request("skills/list", json!({ "cwds": [cwd] }), HANDSHAKE_TIMEOUT).await else {
        return;
    };
    let event = lock(&translator).skills_loaded(&result);
    emit(&tx, vec![event]).await;
}

async fn read_loop(
    stdout: ChildStdout,
    rpc: Arc<Rpc>,
    translator: Arc<Mutex<Translator>>,
    tx: mpsc::Sender<Event>,
    recorder: Option<Arc<Recorder>>,
    cwd: String,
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
                if method == translate::SKILLS_CHANGED {
                    // Em tarefa propria: pedir `skills/list` aqui travaria o proprio leitor (a resposta chega por ele).
                    tokio::spawn(refresh_skills(rpc.clone(), translator.clone(), tx.clone(), cwd.clone()));
                }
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
                emit(&tx, vec![Event::Raw { cli: CLI.into(), payload: json!({ "garbage": l }) }]).await;
            }
        }
    }
    rpc.close().await;
    emit(&tx, vec![Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }]).await;
}

async fn stderr_loop(stderr: ChildStderr, tx: mpsc::Sender<Event>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        emit(&tx, vec![Event::Raw { cli: CLI.into(), payload: json!({ "stderr": line }) }]).await;
    }
}
