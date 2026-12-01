//! Adaptador do Codex: lanca `codex app-server` (JSON-RPC por stdio) e traduz para o contrato do Luna.
//! Protocolo gerado pelo proprio binario: `codex app-server generate-json-schema`.

use crate::adapter::Adapter;
use crate::events::{Decision, Event, Role, State};
use crate::rpc::{classify, id_key, Incoming, Rpc};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout, Command},
    sync::{mpsc, Mutex},
};

const CLI: &str = "codex";

#[derive(Debug, Clone)]
pub struct CodexOptions {
    pub cwd: String,
    /// untrusted | on-request | never
    pub approval_policy: String,
    /// read-only | workspace-write | danger-full-access
    pub sandbox: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermKind {
    Command,
    FileChange,
}

struct Shared {
    tx: mpsc::Sender<Event>,
    perms: Mutex<HashMap<String, (Value, PermKind)>>,
    current_turn: Mutex<Option<String>>,
}

impl Shared {
    async fn emit(&self, ev: Event) {
        let _ = self.tx.send(ev).await;
    }
}

pub struct CodexAdapter {
    opts: CodexOptions,
    rpc: Arc<Rpc>,
    sh: Arc<Shared>,
    child: Child,
    thread_id: Option<String>,
}

impl CodexAdapter {
    pub async fn spawn(opts: CodexOptions) -> Result<(Self, mpsc::Receiver<Event>)> {
        let mut child = Command::new("codex")
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow!("nao consegui lancar `codex app-server`: {e}"))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("sem stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("sem stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("sem stderr"))?;

        let (tx, rx) = mpsc::channel(1024);
        let rpc = Arc::new(Rpc::new(stdin));
        let sh = Arc::new(Shared { tx, perms: Mutex::default(), current_turn: Mutex::default() });

        tokio::spawn(read_loop(stdout, rpc.clone(), sh.clone()));
        tokio::spawn(stderr_loop(stderr, sh.clone()));
        Ok((Self { opts, rpc, sh, child, thread_id: None }, rx))
    }

    async fn initialize(&self) -> Result<Value> {
        let r = self
            .rpc
            .request("initialize", json!({ "clientInfo": { "name": "luna_spike", "title": "Luna spike", "version": "0.0.1" } }))
            .await?;
        self.rpc.notify("initialized").await?;
        Ok(r)
    }

    /// Cria uma sessao nova. Devolve a referencia (thread id) para retomar depois.
    async fn start_thread(&mut self) -> Result<String> {
        let r = self
            .rpc
            .request(
                "thread/start",
                json!({ "cwd": self.opts.cwd, "approvalPolicy": self.opts.approval_policy, "sandbox": self.opts.sandbox }),
            )
            .await?;
        self.session_started(&r).await
    }

    /// Retoma uma sessao pela referencia guardada.
    async fn resume_thread(&mut self, session_ref: &str) -> Result<String> {
        let r = self
            .rpc
            .request(
                "thread/resume",
                json!({ "threadId": session_ref, "cwd": self.opts.cwd, "approvalPolicy": self.opts.approval_policy, "sandbox": self.opts.sandbox }),
            )
            .await?;
        self.session_started(&r).await
    }

    async fn session_started(&mut self, r: &Value) -> Result<String> {
        let id = r["thread"]["id"].as_str().ok_or_else(|| anyhow!("resposta sem thread.id: {r}"))?.to_string();
        self.thread_id = Some(id.clone());
        self.sh
            .emit(Event::SessionStarted { cli: CLI.into(), session_ref: id.clone(), cwd: self.opts.cwd.clone() })
            .await;
        Ok(id)
    }

    async fn send_prompt(&self, text: &str) -> Result<()> {
        let thread_id = self.thread_id.as_deref().ok_or_else(|| anyhow!("sessao nao iniciada"))?;
        self.rpc
            .request("turn/start", json!({ "threadId": thread_id, "input": [{ "type": "text", "text": text, "text_elements": [] }] }))
            .await?;
        Ok(())
    }

    async fn send_permission(&self, id: &str, decision: Decision) -> Result<()> {
        let (raw_id, _kind) = self.sh.perms.lock().await.remove(id).ok_or_else(|| anyhow!("pedido de permissao desconhecido: {id}"))?;
        let wire = match decision {
            Decision::Approve => "accept",
            Decision::ApproveForSession => "acceptForSession",
            Decision::Deny => "decline",
            Decision::Cancel => "cancel",
        };
        self.rpc.reply(&raw_id, json!({ "decision": wire })).await?;
        self.sh.emit(Event::PermissionResolved { id: id.into(), decision: decision.as_str().into() }).await;
        self.sh.emit(Event::Status { state: State::Working, detail: None }).await;
        Ok(())
    }

    async fn send_interrupt(&self) -> Result<()> {
        let thread_id = self.thread_id.as_deref().ok_or_else(|| anyhow!("sessao nao iniciada"))?;
        let turn_id = self.sh.current_turn.lock().await.clone().ok_or_else(|| anyhow!("nenhum turno em andamento"))?;
        self.rpc.request("turn/interrupt", json!({ "threadId": thread_id, "turnId": turn_id })).await?;
        Ok(())
    }

}

impl Adapter for CodexAdapter {
    async fn start(&mut self) -> Result<String> {
        self.initialize().await?;
        self.start_thread().await
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        self.initialize().await?;
        self.resume_thread(session_ref).await
    }

    async fn prompt(&mut self, text: &str) -> Result<()> {
        self.send_prompt(text).await
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        self.send_permission(id, decision).await
    }

    async fn interrupt(&mut self) -> Result<()> {
        self.send_interrupt().await
    }

    async fn close(&mut self) {
        let _ = self.child.kill().await;
    }
}

async fn read_loop(stdout: ChildStdout, rpc: Arc<Rpc>, sh: Arc<Shared>) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        match classify(&line) {
            Incoming::Response { id, result } => {
                if let Some(tx) = rpc.pending.lock().await.remove(&id_key(&id)) {
                    let _ = tx.send(result);
                }
            }
            Incoming::Notification { method, params } => {
                match method.as_str() {
                    "turn/started" => {
                        *sh.current_turn.lock().await = params["turn"]["id"].as_str().map(str::to_string);
                    }
                    "turn/completed" => *sh.current_turn.lock().await = None,
                    _ => {}
                }
                for ev in map_notification(&method, &params) {
                    sh.emit(ev).await;
                }
            }
            Incoming::Request { id, method, params } => match map_server_request(&method, &params) {
                Some((kind, tool, detail)) => {
                    let key = id_key(&id);
                    sh.perms.lock().await.insert(key.clone(), (id, kind));
                    sh.emit(Event::PermissionRequested {
                        id: key,
                        tool,
                        detail,
                        options: ["approve", "approve_session", "deny", "cancel"].map(String::from).to_vec(),
                    })
                    .await;
                    sh.emit(Event::Status { state: State::WaitingPermission, detail: None }).await;
                }
                None => {
                    sh.emit(Event::Raw { cli: CLI.into(), payload: json!({ "unsupported_server_request": method, "params": params }) }).await;
                    let _ = rpc.reply_error(&id, -32601, "nao suportado pelo Luna spike").await;
                }
            },
            Incoming::Garbage(l) => {
                sh.emit(Event::Raw { cli: CLI.into(), payload: json!({ "garbage": l }) }).await;
            }
        }
    }
    sh.emit(Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }).await;
}

async fn stderr_loop(stderr: ChildStderr, sh: Arc<Shared>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        sh.emit(Event::Raw { cli: CLI.into(), payload: json!({ "stderr": line }) }).await;
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn raw(method: &str, params: &Value) -> Event {
    Event::Raw { cli: CLI.into(), payload: json!({ "method": method, "params": params }) }
}

/// Notificacao do Codex -> eventos do Luna. Metodo desconhecido vira `Raw`, nunca erro.
pub fn map_notification(method: &str, p: &Value) -> Vec<Event> {
    match method {
        "turn/started" => vec![Event::Status { state: State::Working, detail: None }],
        "turn/completed" => {
            let status = p["turn"]["status"].as_str().unwrap_or("");
            let ok = status == "completed";
            let error = if ok {
                None
            } else if p["turn"]["error"].is_null() {
                Some(status.to_string())
            } else {
                Some(p["turn"]["error"].to_string())
            };
            vec![Event::TurnFinished { ok, error }, Event::Status { state: State::Idle, detail: None }]
        }
        "item/started" => map_item(&p["item"], true, method, p),
        "item/completed" => map_item(&p["item"], false, method, p),
        "item/agentMessage/delta" => {
            vec![Event::MessageDelta { id: s(&p["itemId"]), role: Role::Assistant, text: s(&p["delta"]) }]
        }
        "item/reasoning/summaryTextDelta" => {
            vec![Event::MessageDelta { id: s(&p["itemId"]), role: Role::Reasoning, text: s(&p["delta"]) }]
        }
        "error" => {
            let detail = p["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| p["error"].to_string());
            vec![Event::Status { state: State::Error, detail: Some(detail) }]
        }
        _ => vec![raw(method, p)],
    }
}

fn map_item(item: &Value, started: bool, method: &str, p: &Value) -> Vec<Event> {
    let id = s(&item["id"]);
    match item["type"].as_str().unwrap_or("") {
        "agentMessage" => {
            if started {
                vec![]
            } else {
                vec![Event::MessageFinal { id, role: Role::Assistant, text: s(&item["text"]) }]
            }
        }
        "userMessage" => {
            if started {
                vec![]
            } else {
                let text = item["content"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                vec![Event::MessageFinal { id, role: Role::User, text }]
            }
        }
        "commandExecution" => {
            if started {
                vec![Event::ToolStarted { id, name: "shell".into(), input: json!({ "command": item["command"], "cwd": item["cwd"] }) }]
            } else {
                vec![Event::ToolFinished { id, status: s(&item["status"]), output: item["aggregatedOutput"].as_str().map(str::to_string) }]
            }
        }
        "fileChange" => {
            if started {
                vec![Event::ToolStarted { id, name: "file_change".into(), input: item["changes"].clone() }]
            } else {
                vec![Event::ToolFinished { id, status: s(&item["status"]), output: None }]
            }
        }
        "mcpToolCall" => {
            if started {
                vec![Event::ToolStarted {
                    id,
                    name: format!("{}/{}", s(&item["server"]), s(&item["tool"])),
                    input: item["arguments"].clone(),
                }]
            } else {
                vec![Event::ToolFinished {
                    id,
                    status: s(&item["status"]),
                    output: (!item["result"].is_null()).then(|| item["result"].to_string()),
                }]
            }
        }
        _ => vec![raw(method, p)],
    }
}

/// Pedido do servidor -> (tipo, ferramenta, detalhe). `None` = nao suportado.
pub fn map_server_request(method: &str, p: &Value) -> Option<(PermKind, String, String)> {
    match method {
        "item/commandExecution/requestApproval" => {
            let cmd = p["command"].as_str().unwrap_or("(comando nao informado)");
            let detail = match p["reason"].as_str() {
                Some(r) => format!("{cmd}  ({r})"),
                None => cmd.to_string(),
            };
            Some((PermKind::Command, "shell".into(), detail))
        }
        "item/fileChange/requestApproval" => {
            let detail = p["reason"].as_str().or(p["grantRoot"].as_str()).unwrap_or("alteracao de arquivos").to_string();
            Some((PermKind::FileChange, "file_change".into(), detail))
        }
        _ => None,
    }
}

// Estes testes usam payloads sinteticos que seguem o esquema gerado pelo binario.
// Depois do primeiro teste real, trocar por fixtures gravadas (specs/api/protocol.md, secao 4).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_da_mensagem_do_agente() {
        let ev = map_notification("item/agentMessage/delta", &json!({ "delta": "oi", "itemId": "i1", "threadId": "t", "turnId": "u" }));
        assert_eq!(ev, vec![Event::MessageDelta { id: "i1".into(), role: Role::Assistant, text: "oi".into() }]);
    }

    #[test]
    fn comando_inicia_e_termina() {
        let started = map_notification("item/started", &json!({ "item": { "type": "commandExecution", "id": "c1", "command": "ls", "cwd": "C:/x" } }));
        assert!(matches!(&started[0], Event::ToolStarted { name, .. } if name == "shell"));
        let done = map_notification(
            "item/completed",
            &json!({ "item": { "type": "commandExecution", "id": "c1", "status": "completed", "aggregatedOutput": "a b" } }),
        );
        assert_eq!(done, vec![Event::ToolFinished { id: "c1".into(), status: "completed".into(), output: Some("a b".into()) }]);
    }

    #[test]
    fn turno_falho_vira_erro() {
        let ev = map_notification("turn/completed", &json!({ "threadId": "t", "turn": { "id": "u", "status": "failed", "items": [], "error": { "message": "boom" } } }));
        assert!(matches!(&ev[0], Event::TurnFinished { ok: false, error: Some(_) }));
        assert!(matches!(&ev[1], Event::Status { state: State::Idle, .. }));
    }

    /// S8: metodo ou item desconhecido vira Raw, sem panico e sem derrubar a GUI.
    #[test]
    fn desconhecido_vira_raw() {
        assert!(matches!(&map_notification("metodo/que/nao/existe", &json!({ "x": 1 }))[0], Event::Raw { .. }));
        assert!(matches!(&map_notification("item/completed", &json!({ "item": { "type": "tipoNovo", "id": "z" } }))[0], Event::Raw { .. }));
        assert!(matches!(&map_notification("item/completed", &Value::Null)[0], Event::Raw { .. }));
    }

    #[test]
    fn pedidos_de_aprovacao() {
        let (k, tool, detail) = map_server_request("item/commandExecution/requestApproval", &json!({ "command": "rm x", "reason": "fora do sandbox" })).unwrap();
        assert_eq!((k, tool.as_str()), (PermKind::Command, "shell"));
        assert!(detail.contains("rm x") && detail.contains("fora do sandbox"));
        assert!(map_server_request("item/fileChange/requestApproval", &json!({ "grantRoot": "C:/p" })).is_some());
        assert!(map_server_request("item/permissions/requestApproval", &json!({})).is_none());
    }
}
