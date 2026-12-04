//! Adaptador do Claude Code: lanca `claude` em `stream-json` nos dois sentidos, como o Agent SDK
//! faz, e traduz para o contrato do Luna. Permissoes por `--permission-prompt-tool stdio`.
//!
//! Este modulo so faz a E/S. Toda a traducao esta em [`translate::Translator`] (sem E/S, testavel).

mod translate;

pub use translate::{ControlReply, LineOutcome, Translator};
use translate::{auto_approve_reply, commands_event, COMMANDS_INIT_ID};

use crate::{
    process::{command, resolve_command},
    record::Recorder,
    rpc::write_error,
    Adapter, Error, Result,
};
use luna_protocol::{
    api::{ModelInfo, QuestionAnswer, QuestionRespondOutcome},
    Decision, Event, State,
};
use serde_json::{json, Value};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
    sync::{mpsc, Mutex as AsyncMutex},
};

const CLI: &str = "claude";

#[derive(Debug, Clone)]
pub struct ClaudeOptions {
    /// Executavel (ex.: "claude"); resolvido no PATH, inclusive atalhos `.cmd` do npm no Windows.
    pub command: String,
    pub cwd: PathBuf,
    /// `default` | `acceptEdits` | `plan` | `dontAsk` | `bypassPermissions`
    pub permission_mode: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Grava as linhas trocadas com a CLI neste arquivo (para criar fixtures; ver `Recorder`).
    pub record_to: Option<PathBuf>,
    /// Variaveis de ambiente extras injetadas no processo da CLI.
    pub env: Vec<(String, String)>,
}

impl ClaudeOptions {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            command: CLI.into(),
            cwd: cwd.into(),
            permission_mode: "default".into(),
            model: None,
            effort: None,
            record_to: None,
            env: Vec::new(),
        }
    }
}

pub struct ClaudeAdapter {
    opts: ClaudeOptions,
    translator: Arc<Mutex<Translator>>,
    tx: mpsc::Sender<Event>,
    stdin: Arc<AsyncMutex<Option<ChildStdin>>>,
    recorder: Option<Arc<Recorder>>,
    child: Option<Child>,
    next_req: AtomicU64,
    auto_approve_tools: Arc<AtomicBool>,
}

fn lock(t: &Mutex<Translator>) -> std::sync::MutexGuard<'_, Translator> {
    t.lock().unwrap_or_else(|e| e.into_inner())
}

async fn emit(tx: &mpsc::Sender<Event>, events: Vec<Event>) {
    for ev in events {
        let _ = tx.send(ev).await;
    }
}

/// Gera um UUID v4 valido a partir de entropia do SO (`RandomState`) + contador atomico.
fn new_uuid_v4() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut b = [0u8; 16];
    let hi = RandomState::new().build_hasher().finish() ^ SEQ.fetch_add(1, Ordering::Relaxed);
    let lo = RandomState::new().build_hasher().finish();
    b[..8].copy_from_slice(&hi.to_be_bytes());
    b[8..].copy_from_slice(&lo.to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

impl ClaudeAdapter {
    /// Cria o adaptador (a CLI e lancada em `start` ou `resume`, que recebem `--session-id` / `--resume`).
    pub fn new(opts: ClaudeOptions) -> (Self, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel(1024);
        let auto_approve = opts.permission_mode == "bypassPermissions";
        (
            Self {
                opts,
                translator: Arc::new(Mutex::new(Translator::new())),
                tx,
                stdin: Arc::new(AsyncMutex::new(None)),
                recorder: None,
                child: None,
                next_req: AtomicU64::new(1),
                auto_approve_tools: Arc::new(AtomicBool::new(auto_approve)),
            },
            rx,
        )
    }

    /// Consulta a lista real de modelos do Claude Code via `control_request` (`initialize`).
    pub async fn probe_models(opts: &ClaudeOptions) -> Result<Vec<ModelInfo>> {
        let program = resolve_command(&opts.command);
        let mut cmd = command(&program);
        cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--input-format", "stream-json"])
            .current_dir(&opts.cwd)
            .envs(opts.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn()
            .map_err(|source| Error::Spawn { command: program.display().to_string(), source })?;

        let mut stdin = child.stdin.take().ok_or_else(|| Error::Protocol("sem stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Protocol("sem stdout".into()))?;
        let mut stderr = child.stderr.take().ok_or_else(|| Error::Protocol("sem stderr".into()))?;

        let req = b"{\"type\":\"control_request\",\"request_id\":\"probe-1\",\"request\":{\"subtype\":\"initialize\"}}\n";
        escreve_linha(&mut stdin, req).await?;

        let mut lines = BufReader::new(stdout).lines();
        let res = tokio::time::timeout(Duration::from_secs(8), async {
            while let Some(line) = lines.next_line().await? {
                let Ok(val) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if val["type"] != "control_response" {
                    continue;
                }
                if val["response"]["request_id"] != "probe-1" {
                    continue;
                }
                if val["response"]["subtype"] == "error" {
                    let msg = val["response"]["error"].as_str().unwrap_or("erro no initialize").to_string();
                    if looks_like_auth_error(&msg) {
                        return Err(Error::NotAuthenticated { hint: "claude auth login".into() });
                    }
                    return Err(Error::Protocol(msg));
                }
                return Translator::models_from_initialize(&val);
            }
            let mut err_buf = String::new();
            let _ = stderr.read_to_string(&mut err_buf).await;
            if looks_like_auth_error(&err_buf) {
                return Err(Error::NotAuthenticated { hint: "claude auth login".into() });
            }
            Err(Error::Protocol(format!("claude encerrou antes do initialize: {}", err_buf.trim())))
        })
        .await;

        let _ = child.kill().await;
        match res {
            Ok(inner) => inner,
            Err(_) => Err(Error::Timeout("claude initialize excedeu 8 s".into())),
        }
    }

    async fn spawn_process(&mut self, session_args: [&str; 2]) -> Result<(BufReader<ChildStdout>, Option<Arc<Recorder>>)> {
        if self.child.is_some() {
            return Err(Error::State("sessao do claude ja iniciada".into()));
        }
        let recorder = self.opts.record_to.as_deref().map(Recorder::create).transpose()?.map(Arc::new);
        let program = resolve_command(&self.opts.command);
        let cli_perm_mode = if self.opts.permission_mode == "bypassPermissions" {
            "default"
        } else {
            self.opts.permission_mode.as_str()
        };
        let mut cmd = command(&program);
        cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--input-format", "stream-json"])
            .args(["--include-partial-messages", "--permission-prompt-tool", "stdio"])
            .envs(self.opts.env.iter().map(|(k, v)| (k, v)))
            .args(["--permission-mode", cli_perm_mode])
            .args(session_args);
        if let Some(m) = &self.opts.model {
            cmd.args(["--model", m]);
        }
        if let Some(e) = &self.opts.effort {
            cmd.args(["--effort", e]);
        }
        let mut child = cmd
            .current_dir(&self.opts.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| Error::Spawn { command: program.display().to_string(), source })?;
        let stdin = child.stdin.take().ok_or_else(|| Error::Protocol("sem stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Protocol("sem stdout".into()))?;
        let stderr = child.stderr.take().ok_or_else(|| Error::Protocol("sem stderr".into()))?;

        self.recorder = recorder.clone();
        *self.stdin.lock().await = Some(stdin);
        tokio::spawn(stderr_loop(stderr, self.tx.clone()));
        self.child = Some(child);
        Ok((BufReader::new(stdout), recorder))
    }

    async fn launch(&mut self, session_args: [&str; 2]) -> Result<()> {
        let (stdout, recorder) = self.spawn_process(session_args).await?;
        tokio::spawn(read_lines_loop(
            stdout.lines(),
            self.stdin.clone(),
            self.translator.clone(),
            self.tx.clone(),
            recorder,
            self.auto_approve_tools.clone(),
        ));
        Ok(())
    }

    async fn send(&self, v: &Value) -> Result<()> {
        send_to(&self.stdin, self.recorder.as_deref(), v).await
    }

    /// Pede a lista de comandos (`initialize`). A resposta chega pelo leitor de linhas e vira
    /// `commands_available`. Falha de envio nao derruba a sessao: so fica sem lista.
    async fn request_commands(&self) {
        let _ = self
            .send(&json!({ "type": "control_request", "request_id": COMMANDS_INIT_ID, "request": { "subtype": "initialize" } }))
            .await;
    }

    async fn announce(&self, session_ref: &str) {
        emit(
            &self.tx,
            vec![Event::SessionStarted {
                cli: CLI.into(),
                session_ref: session_ref.into(),
                cwd: self.opts.cwd.display().to_string(),
            }],
        )
        .await;
    }
}

async fn send_to<W: tokio::io::AsyncWrite + Unpin>(stdin: &AsyncMutex<Option<W>>, recorder: Option<&Recorder>, v: &Value) -> Result<()> {
    if let Some(r) = recorder {
        r.record_out(v);
    }
    let mut line = serde_json::to_vec(v).map_err(|e| Error::Protocol(e.to_string()))?;
    line.push(b'\n');
    let mut g = stdin.lock().await;
    let stdin = g.as_mut().ok_or_else(|| Error::State("processo do claude nao iniciado".into()))?;
    escreve_linha(stdin, &line).await
}

/// Escreve bytes na entrada da CLI. Pipe quebrado (a CLI ja encerrou) vira `Error::Closed`, a mesma
/// regra do `rpc.rs`; os demais erros de E/S continuam `Error::Io`.
async fn escreve_linha<W: tokio::io::AsyncWrite + Unpin>(stdin: &mut W, bytes: &[u8]) -> Result<()> {
    stdin.write_all(bytes).await.map_err(write_error)?;
    stdin.flush().await.map_err(write_error)?;
    Ok(())
}

impl Adapter for ClaudeAdapter {
    async fn start(&mut self) -> Result<String> {
        let id = new_uuid_v4();
        self.launch(["--session-id", &id]).await?;
        self.request_commands().await;
        self.announce(&id).await;
        Ok(id)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        let (stdout, recorder) = self.spawn_process(["--resume", session_ref]).await?;
        self.send(&json!({
            "type": "control_request",
            "request_id": "resume-init",
            "request": { "subtype": "initialize" }
        }))
        .await?;

        let mut lines = stdout.lines();
        let wait = tokio::time::timeout(Duration::from_secs(8), async {
            while let Some(line) = lines.next_line().await? {
                if line.trim().is_empty() {
                    continue;
                }
                if let Some(r) = &recorder {
                    r.record_in(&line);
                }
                let Ok(val) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if val["type"] == "result" && val["is_error"] == true {
                    let msg = val["errors"]
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(|e| e.as_str())
                        .or_else(|| val["result"].as_str())
                        .unwrap_or("sessao nao encontrada")
                        .to_string();
                    if val["startup_failure_reason"] == "resume_target_not_found"
                        || msg.to_ascii_lowercase().contains("no conversation found")
                    {
                        return Err(Error::ResumeRejected(msg));
                    }
                    if looks_like_auth_error(&msg) {
                        return Err(Error::NotAuthenticated { hint: "claude auth login".into() });
                    }
                    return Err(Error::Protocol(msg));
                }
                if val["type"] == "control_response" && val["response"]["request_id"] == "resume-init" {
                    if val["response"]["subtype"] == "error" {
                        let msg = val["response"]["error"].as_str().unwrap_or("erro no initialize").to_string();
                        if looks_like_auth_error(&msg) {
                            return Err(Error::NotAuthenticated { hint: "claude auth login".into() });
                        }
                        return Err(Error::Protocol(msg));
                    }
                    return Ok(val);
                }
            }
            Err(Error::ResumeRejected("claude encerrou ao retomar a sessao".into()))
        })
        .await;

        match wait {
            Ok(Ok(init)) => {
                tokio::spawn(read_lines_loop(
                    lines,
                    self.stdin.clone(),
                    self.translator.clone(),
                    self.tx.clone(),
                    recorder,
                    self.auto_approve_tools.clone(),
                ));
                self.announce(session_ref).await;
                // A resposta ao initialize ja foi lida aqui; a lista de comandos sai dela.
                emit(&self.tx, commands_event(&init).into_iter().collect()).await;
                Ok(session_ref.to_string())
            }
            Ok(Err(e)) => {
                self.close().await;
                Err(e)
            }
            Err(_) => {
                self.close().await;
                Err(Error::Timeout("claude resume initialize excedeu 8 s".into()))
            }
        }
    }

    async fn prompt(&mut self, text: &str) -> Result<()> {
        self.send(&json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null }))
            .await?;
        let events = lock(&self.translator).begin_turn();
        emit(&self.tx, events).await;
        Ok(())
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        let reply = lock(&self.translator).respond_permission(id, decision)?;
        self.send(&reply.payload).await?;
        emit(&self.tx, reply.events).await;
        Ok(())
    }

    async fn respond_question(&mut self, id: &str, outcome: QuestionRespondOutcome, answers: &[QuestionAnswer]) -> Result<()> {
        let reply = lock(&self.translator).respond_question(id, outcome, answers)?;
        self.send(&reply.payload).await?;
        emit(&self.tx, reply.events).await;
        Ok(())
    }

    async fn set_model(&mut self, model: &str, effort: Option<&str>) -> Result<()> {
        self.opts.model = Some(model.to_string());
        self.opts.effort = effort.map(str::to_string);
        if self.stdin.lock().await.is_some() {
            let id = format!("req-{}", self.next_req.fetch_add(1, Ordering::Relaxed));
            self.send(&json!({
                "type": "control_request",
                "request_id": id,
                "request": { "subtype": "set_model", "model": model }
            }))
            .await?;
        }
        Ok(())
    }

    async fn set_permission_mode(&mut self, mode: &str) -> Result<()> {
        let (mapped, auto) = match mode {
            "ask" => ("default", false),
            "allow_all" => ("bypassPermissions", true),
            other => return Err(Error::Unsupported(format!("modo de permissao invalido: {other}"))),
        };
        self.opts.permission_mode = mapped.to_string();
        self.auto_approve_tools.store(auto, Ordering::Relaxed);
        if self.stdin.lock().await.is_some() {
            let id = format!("req-{}", self.next_req.fetch_add(1, Ordering::Relaxed));
            self.send(&json!({
                "type": "control_request",
                "request_id": id,
                "request": { "subtype": "set_permission_mode", "mode": "default" }
            }))
            .await?;
        }
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<()> {
        let id = format!("req-{}", self.next_req.fetch_add(1, Ordering::Relaxed));
        self.send(&json!({ "type": "control_request", "request_id": id, "request": { "subtype": "interrupt" } }))
            .await
    }

    async fn close(&mut self) {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill().await;
        }
    }
}

/// Auto-aprova a linha se aplicavel. `false` = nao auto-aprovada (nao aplicavel ou envio falhou):
/// o pedido segue para o tradutor e aparece ao usuario em vez de travar o turno em silencio.
async fn try_auto_approve<W: tokio::io::AsyncWrite + Unpin>(
    stdin: &AsyncMutex<Option<W>>,
    recorder: Option<&Recorder>,
    line: &str,
    allow_all: bool,
) -> bool {
    let Some(reply) = auto_approve_reply(line, allow_all) else {
        return false;
    };
    send_to(stdin, recorder, &reply).await.is_ok()
}

async fn read_lines_loop(
    mut lines: tokio::io::Lines<BufReader<ChildStdout>>,
    stdin: Arc<AsyncMutex<Option<ChildStdin>>>,
    translator: Arc<Mutex<Translator>>,
    tx: mpsc::Sender<Event>,
    recorder: Option<Arc<Recorder>>,
    auto_approve_tools: Arc<AtomicBool>,
) {
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(r) = &recorder {
            r.record_in(&line);
        }
        if try_auto_approve(&stdin, recorder.as_deref(), &line, auto_approve_tools.load(Ordering::Relaxed)).await {
            continue;
        }
        let outcome = lock(&translator).on_line(&line);
        emit(&tx, outcome.events).await;
        if let Some(reply) = outcome.reply {
            let _ = send_to(&stdin, recorder.as_deref(), &reply).await;
        }
    }
    emit(&tx, vec![Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }]).await;
}

async fn stderr_loop(stderr: ChildStderr, tx: mpsc::Sender<Event>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        emit(&tx, vec![Event::Raw { cli: CLI.into(), payload: json!({ "stderr": line }) }]).await;
    }
}

fn looks_like_auth_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("not logged in")
        || lower.contains("please run /login")
        || lower.contains("authentication")
        || lower.contains("unauthorized")
        || lower.contains("auth login")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use tokio::io::DuplexStream;

    const BASH_REQUEST: &str = r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#;

    /// Sem processo, o envio da auto-aprovacao falha: o pedido NAO pode sumir em silencio.
    #[tokio::test]
    async fn falha_ao_enviar_auto_aprovacao_devolve_falso_para_seguir_como_pedido() {
        let stdin: AsyncMutex<Option<DuplexStream>> = AsyncMutex::new(None);
        assert!(!try_auto_approve(&stdin, None, BASH_REQUEST, true).await);
    }

    /// Escritor que falha como um pipe ja fechado pela CLI: no `write` (`so_no_flush = false`) ou
    /// so no `flush`.
    struct EscritorFalho {
        kind: io::ErrorKind,
        so_no_flush: bool,
    }

    impl tokio::io::AsyncWrite for EscritorFalho {
        fn poll_write(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>, buf: &[u8]) -> std::task::Poll<io::Result<usize>> {
            if self.so_no_flush {
                std::task::Poll::Ready(Ok(buf.len()))
            } else {
                std::task::Poll::Ready(Err(io::Error::from(self.kind)))
            }
        }
        fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Err(io::Error::from(self.kind)))
        }
        fn poll_shutdown(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    /// Repro: a CLI ja encerrou e o pipe quebrado tem que virar `Closed` (como no `rpc.rs`), tanto
    /// na escrita quanto no flush. Hoje sai `Error::Io`, e o plano B do resume nao dispara.
    #[tokio::test]
    async fn escrita_em_pipe_quebrado_vira_closed() {
        for so_no_flush in [false, true] {
            let stdin = AsyncMutex::new(Some(EscritorFalho { kind: io::ErrorKind::BrokenPipe, so_no_flush }));
            let r = send_to(&stdin, None, &json!({ "type": "control_request" })).await;
            assert!(matches!(r, Err(Error::Closed(_))), "so_no_flush={so_no_flush}: esperava Closed, veio {r:?}");
        }
    }

    /// Contrato: outros erros de E/S continuam `Error::Io`.
    #[tokio::test]
    async fn outros_erros_de_escrita_continuam_io() {
        let stdin = AsyncMutex::new(Some(EscritorFalho { kind: io::ErrorKind::PermissionDenied, so_no_flush: false }));
        let r = send_to(&stdin, None, &json!({ "type": "control_request" })).await;
        assert!(matches!(r, Err(Error::Io(_))), "esperava Io, veio {r:?}");
    }

    /// Caminho de sucesso com entrada em memoria: a resposta `allow` chega a entrada da CLI.
    #[tokio::test]
    async fn auto_aprovacao_escreve_allow_na_entrada_da_cli() {
        let (escrita, leitura) = tokio::io::duplex(4096);
        let stdin = AsyncMutex::new(Some(escrita));
        assert!(try_auto_approve(&stdin, None, BASH_REQUEST, true).await);
        let linha = BufReader::new(leitura).lines().next_line().await.unwrap().expect("nenhuma linha enviada");
        let v: Value = serde_json::from_str(&linha).unwrap();
        assert_eq!(v["type"], "control_response");
        assert_eq!(v["response"]["request_id"], "r1");
        assert_eq!(v["response"]["response"]["behavior"], "allow");
    }
}
