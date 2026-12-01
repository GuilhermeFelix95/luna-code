//! Adaptador do Claude Code: lanca `claude` em stream-json nos dois sentidos, como o Agent SDK faz,
//! e traduz para o contrato do Luna. Permissoes por `--permission-prompt-tool stdio`
//! (control_request `can_use_tool` -> control_response). Protocolo lido em `sdk.d.ts` do
//! pacote @anthropic-ai/claude-agent-sdk 0.3.333 (so leitura; nada foi copiado).

use crate::adapter::Adapter;
use crate::events::{Decision, Event, Role, State};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command},
    sync::{mpsc, Mutex},
};

const CLI: &str = "claude";

#[derive(Debug, Clone)]
pub struct ClaudeOptions {
    pub cwd: String,
    /// default | acceptEdits | plan | dontAsk | bypassPermissions
    pub permission_mode: String,
}

struct PendingPerm {
    input: Value,
    suggestions: Value,
}

struct Shared {
    tx: mpsc::Sender<Event>,
    perms: Mutex<HashMap<String, PendingPerm>>,
    stdin: Mutex<Option<ChildStdin>>,
}

impl Shared {
    async fn emit(&self, ev: Event) {
        let _ = self.tx.send(ev).await;
    }

    async fn send(&self, v: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(v)?;
        line.push(b'\n');
        let mut g = self.stdin.lock().await;
        let stdin = g.as_mut().ok_or_else(|| anyhow!("processo do claude nao iniciado"))?;
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
    }
}

pub struct ClaudeAdapter {
    opts: ClaudeOptions,
    sh: Arc<Shared>,
    child: Option<Child>,
}

impl ClaudeAdapter {
    pub fn new(opts: ClaudeOptions) -> (Self, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel(1024);
        let sh = Arc::new(Shared { tx, perms: Mutex::default(), stdin: Mutex::default() });
        (Self { opts, sh, child: None }, rx)
    }

    async fn launch(&mut self, session_args: [&str; 2]) -> Result<()> {
        let mut child = Command::new("claude")
            .args(["-p", "--output-format", "stream-json", "--verbose", "--input-format", "stream-json"])
            .args(["--include-partial-messages", "--permission-prompt-tool", "stdio"])
            .args(["--permission-mode", &self.opts.permission_mode])
            .args(session_args)
            .current_dir(&self.opts.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow!("nao consegui lancar `claude`: {e}"))?;
        *self.sh.stdin.lock().await = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("sem stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("sem stderr"))?;
        tokio::spawn(read_loop(stdout, self.sh.clone()));
        tokio::spawn(stderr_loop(stderr, self.sh.clone()));
        self.child = Some(child);
        Ok(())
    }

    async fn announce(&self, session_ref: &str) {
        self.sh
            .emit(Event::SessionStarted { cli: CLI.into(), session_ref: session_ref.into(), cwd: self.opts.cwd.clone() })
            .await;
    }
}

impl Adapter for ClaudeAdapter {
    async fn start(&mut self) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.launch(["--session-id", &id]).await?;
        self.announce(&id).await;
        Ok(id)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        self.launch(["--resume", session_ref]).await?;
        self.announce(session_ref).await;
        Ok(session_ref.to_string())
    }

    async fn prompt(&mut self, text: &str) -> Result<()> {
        self.sh
            .send(&json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null }))
            .await?;
        self.sh.emit(Event::Status { state: State::Working, detail: None }).await;
        Ok(())
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        let p = self.sh.perms.lock().await.remove(id).ok_or_else(|| anyhow!("pedido de permissao desconhecido: {id}"))?;
        let result = match decision {
            Decision::Approve => json!({ "behavior": "allow", "updatedInput": p.input }),
            Decision::ApproveForSession => {
                json!({ "behavior": "allow", "updatedInput": p.input, "updatedPermissions": p.suggestions })
            }
            Decision::Deny => json!({ "behavior": "deny", "message": "Negado pelo usuario no Luna" }),
            Decision::Cancel => json!({ "behavior": "deny", "message": "Cancelado pelo usuario no Luna", "interrupt": true }),
        };
        self.sh
            .send(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": result } }))
            .await?;
        self.sh.emit(Event::PermissionResolved { id: id.into(), decision: decision.as_str().into() }).await;
        self.sh.emit(Event::Status { state: State::Working, detail: None }).await;
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<()> {
        self.sh
            .send(&json!({ "type": "control_request", "request_id": uuid::Uuid::new_v4().to_string(), "request": { "subtype": "interrupt" } }))
            .await
    }

    async fn close(&mut self) {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill().await;
        }
    }
}

async fn read_loop(stdout: ChildStdout, sh: Arc<Shared>) {
    let mut lines = BufReader::new(stdout).lines();
    let mut state = MapState::default();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            sh.emit(Event::Raw { cli: CLI.into(), payload: json!({ "garbage": line }) }).await;
            continue;
        };
        match v["type"].as_str() {
            Some("control_request") => handle_control_request(&v, &sh).await,
            Some("control_cancel_request") => {
                let id = v["request_id"].as_str().unwrap_or_default().to_string();
                if sh.perms.lock().await.remove(&id).is_some() {
                    sh.emit(Event::PermissionResolved { id, decision: "cancelled".into() }).await;
                }
            }
            _ => {
                for ev in map_message(&v, &mut state) {
                    sh.emit(ev).await;
                }
            }
        }
    }
    sh.emit(Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }).await;
}

async fn handle_control_request(v: &Value, sh: &Shared) {
    let id = v["request_id"].as_str().unwrap_or_default().to_string();
    let req = &v["request"];
    match map_permission_request(req) {
        Some((tool, detail)) => {
            sh.perms.lock().await.insert(
                id.clone(),
                PendingPerm { input: req["input"].clone(), suggestions: req.get("permission_suggestions").cloned().unwrap_or(json!([])) },
            );
            sh.emit(Event::PermissionRequested {
                id,
                tool,
                detail,
                options: ["approve", "approve_session", "deny", "cancel"].map(String::from).to_vec(),
            })
            .await;
            sh.emit(Event::Status { state: State::WaitingPermission, detail: None }).await;
        }
        None => {
            sh.emit(Event::Raw { cli: CLI.into(), payload: v.clone() }).await;
            let _ = sh
                .send(&json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": "nao suportado pelo Luna spike" } }))
                .await;
        }
    }
}

async fn stderr_loop(stderr: ChildStderr, sh: Arc<Shared>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        sh.emit(Event::Raw { cli: CLI.into(), payload: json!({ "stderr": line }) }).await;
    }
}

#[derive(Default)]
pub struct MapState {
    msg_id: String,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn raw(v: &Value) -> Event {
    Event::Raw { cli: CLI.into(), payload: v.clone() }
}

/// Texto de um `content` de tool_result (string ou lista de blocos de texto).
fn text_of(content: &Value) -> Option<String> {
    match content {
        Value::String(t) => Some(t.clone()),
        Value::Array(a) => {
            let t = a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
            (!t.is_empty()).then_some(t)
        }
        _ => None,
    }
}

/// Mensagem do stream-json do Claude -> eventos do Luna. Tipo desconhecido vira `Raw`, nunca erro.
pub fn map_message(v: &Value, st: &mut MapState) -> Vec<Event> {
    match v["type"].as_str().unwrap_or("") {
        "stream_event" => {
            let e = &v["event"];
            match e["type"].as_str().unwrap_or("") {
                "message_start" => {
                    st.msg_id = s(&e["message"]["id"]);
                    vec![]
                }
                "content_block_delta" => {
                    let id = format!("{}:{}", st.msg_id, e["index"]);
                    match e["delta"]["type"].as_str().unwrap_or("") {
                        "text_delta" => vec![Event::MessageDelta { id, role: Role::Assistant, text: s(&e["delta"]["text"]) }],
                        "thinking_delta" => vec![Event::MessageDelta { id, role: Role::Reasoning, text: s(&e["delta"]["thinking"]) }],
                        _ => vec![],
                    }
                }
                _ => vec![],
            }
        }
        "assistant" => {
            let mid = s(&v["message"]["id"]);
            let Some(blocks) = v["message"]["content"].as_array() else { return vec![raw(v)] };
            blocks
                .iter()
                .enumerate()
                .filter_map(|(i, b)| match b["type"].as_str().unwrap_or("") {
                    "text" => Some(Event::MessageFinal { id: format!("{mid}:{i}"), role: Role::Assistant, text: s(&b["text"]) }),
                    "thinking" => Some(Event::MessageFinal { id: format!("{mid}:{i}"), role: Role::Reasoning, text: s(&b["thinking"]) }),
                    "tool_use" => Some(Event::ToolStarted { id: s(&b["id"]), name: s(&b["name"]), input: b["input"].clone() }),
                    _ => None,
                })
                .collect()
        }
        "user" => v["message"]["content"]
            .as_array()
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_result")
                    .map(|b| Event::ToolFinished {
                        id: s(&b["tool_use_id"]),
                        status: if b["is_error"] == true { "error".into() } else { "completed".into() },
                        output: text_of(&b["content"]),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        "result" => {
            let is_error = v["is_error"] == true;
            let error = is_error.then(|| v["result"].as_str().map(str::to_string).unwrap_or_else(|| s(&v["subtype"])));
            vec![Event::TurnFinished { ok: !is_error, error }, Event::Status { state: State::Idle, detail: None }]
        }
        _ => vec![raw(v)],
    }
}

/// Pedido `can_use_tool` -> (ferramenta, detalhe). `None` = outro tipo de control_request (nao suportado).
pub fn map_permission_request(req: &Value) -> Option<(String, String)> {
    if req["subtype"] != "can_use_tool" {
        return None;
    }
    let tool = s(&req["tool_name"]);
    let input = &req["input"];
    let detail = ["command", "file_path", "path", "url", "pattern"]
        .iter()
        .find_map(|k| input[k].as_str())
        .map(str::to_string)
        .or_else(|| req["title"].as_str().map(str::to_string))
        .unwrap_or_else(|| input.to_string());
    Some((tool, detail))
}

// Payloads sinteticos baseados nos tipos do SDK. Trocar por fixtures gravadas apos o teste real.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deltas_usam_o_mesmo_id_do_texto_final() {
        let mut st = MapState::default();
        assert!(map_message(&json!({ "type": "stream_event", "event": { "type": "message_start", "message": { "id": "m1" } } }), &mut st).is_empty());
        let d = map_message(&json!({ "type": "stream_event", "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "oi" } } }), &mut st);
        let f = map_message(&json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "text", "text": "oi" }] } }), &mut st);
        assert_eq!(d, vec![Event::MessageDelta { id: "m1:0".into(), role: Role::Assistant, text: "oi".into() }]);
        assert_eq!(f, vec![Event::MessageFinal { id: "m1:0".into(), role: Role::Assistant, text: "oi".into() }]);
    }

    #[test]
    fn ferramenta_inicia_e_termina() {
        let mut st = MapState::default();
        let a = map_message(&json!({ "type": "assistant", "message": { "id": "m", "content": [{ "type": "tool_use", "id": "tu1", "name": "Bash", "input": { "command": "ls" } }] } }), &mut st);
        assert!(matches!(&a[0], Event::ToolStarted { id, name, .. } if id == "tu1" && name == "Bash"));
        let u = map_message(&json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "tu1", "content": "a b", "is_error": false }] } }), &mut st);
        assert_eq!(u, vec![Event::ToolFinished { id: "tu1".into(), status: "completed".into(), output: Some("a b".into()) }]);
    }

    #[test]
    fn resultado_com_erro() {
        let mut st = MapState::default();
        let r = map_message(&json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "result": "falhou" }), &mut st);
        assert!(matches!(&r[0], Event::TurnFinished { ok: false, error: Some(e) } if e == "falhou"));
    }

    /// S8: tipo desconhecido ou formato inesperado vira Raw/vazio, sem panico.
    #[test]
    fn desconhecido_nao_derruba() {
        let mut st = MapState::default();
        assert!(matches!(&map_message(&json!({ "type": "tipo_novo" }), &mut st)[0], Event::Raw { .. }));
        assert!(matches!(&map_message(&json!({ "type": "assistant", "message": 42 }), &mut st)[0], Event::Raw { .. }));
        assert!(map_message(&Value::Null, &mut st).len() == 1);
    }

    #[test]
    fn pedido_de_permissao() {
        let (tool, detail) = map_permission_request(&json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "rm x" } })).unwrap();
        assert_eq!((tool.as_str(), detail.as_str()), ("Bash", "rm x"));
        assert!(map_permission_request(&json!({ "subtype": "hook_callback" })).is_none());
    }
}
