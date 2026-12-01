//! Adaptador ACP generico (Agent Client Protocol v1: JSON-RPC 2.0 por linhas sobre stdio).
//! Serve para qualquer CLI que fale ACP (`opencode acp`, `gemini --acp`).
//! Esquema lido em `@agentclientprotocol/sdk` 2.12.0 (so leitura). O cliente nao anuncia
//! capacidades de arquivo nem de terminal: o proprio agente executa suas ferramentas.

use crate::adapter::Adapter;
use crate::events::{Decision, Event, Role, State};
use crate::rpc::{classify, id_key, Incoming, Rpc};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout, Command},
    sync::{mpsc, Mutex},
};

#[derive(Debug, Clone)]
pub struct AcpOptions {
    /// Nome no contrato do Luna (ex.: "opencode").
    pub cli: String,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
}

struct Pending {
    raw_id: Value,
    /// (optionId, kind) como veio no pedido.
    options: Vec<(String, String)>,
}

#[derive(Default)]
struct Acc {
    assistant: String,
    reasoning: String,
    turn: u64,
}

struct Shared {
    cli: String,
    tx: mpsc::Sender<Event>,
    perms: Mutex<HashMap<String, Pending>>,
    acc: Mutex<Acc>,
}

impl Shared {
    async fn emit(&self, ev: Event) {
        let _ = self.tx.send(ev).await;
    }
}

pub struct AcpAdapter {
    opts: AcpOptions,
    rpc: Arc<Rpc>,
    sh: Arc<Shared>,
    child: Child,
    session_id: Option<String>,
    caps: Value,
    initialized: bool,
}

impl AcpAdapter {
    pub async fn spawn(opts: AcpOptions) -> Result<(Self, mpsc::Receiver<Event>)> {
        let mut child = Command::new(&opts.command)
            .args(&opts.args)
            .current_dir(&opts.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow!("nao consegui lancar `{}`: {e}", opts.command))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("sem stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("sem stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("sem stderr"))?;
        let (tx, rx) = mpsc::channel(1024);
        let rpc = Arc::new(Rpc::new_v2(stdin));
        let sh = Arc::new(Shared { cli: opts.cli.clone(), tx, perms: Mutex::default(), acc: Mutex::default() });
        tokio::spawn(read_loop(stdout, rpc.clone(), sh.clone()));
        tokio::spawn(stderr_loop(stderr, sh.clone()));
        Ok((Self { opts, rpc, sh, child, session_id: None, caps: Value::Null, initialized: false }, rx))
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
                    "clientInfo": { "name": "luna_spike", "title": "Luna spike", "version": "0.0.1" }
                }),
            )
            .await?;
        self.caps = r["agentCapabilities"].clone();
        self.initialized = true;
        Ok(())
    }

    async fn announce(&mut self, id: &str) -> String {
        self.session_id = Some(id.to_string());
        self.sh
            .emit(Event::SessionStarted { cli: self.opts.cli.clone(), session_ref: id.into(), cwd: self.opts.cwd.clone() })
            .await;
        id.to_string()
    }

    fn session(&self) -> Result<String> {
        self.session_id.clone().ok_or_else(|| anyhow!("sessao nao iniciada"))
    }
}

impl Adapter for AcpAdapter {
    async fn start(&mut self) -> Result<String> {
        self.initialize().await?;
        let r = self.rpc.request("session/new", json!({ "cwd": self.opts.cwd, "mcpServers": [] })).await?;
        let id = r["sessionId"].as_str().ok_or_else(|| anyhow!("session/new sem sessionId: {r}"))?.to_string();
        Ok(self.announce(&id).await)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        self.initialize().await?;
        let params = json!({ "sessionId": session_ref, "cwd": self.opts.cwd, "mcpServers": [] });
        // Prefere `session/resume` (sem repetir o historico); senao `session/load` (o agente reenvia o historico).
        if !self.caps["sessionCapabilities"]["resume"].is_null() {
            self.rpc.request("session/resume", params).await?;
        } else if self.caps["loadSession"] == true {
            self.rpc.request("session/load", params).await?;
        } else {
            bail!("a CLI nao anuncia suporte a retomar sessao (capacidades: {})", self.caps);
        }
        Ok(self.announce(session_ref).await)
    }

    /// Nao bloqueia: `session/prompt` so responde no fim do turno; a resposta vira `turn_finished`.
    async fn prompt(&mut self, text: &str) -> Result<()> {
        let sid = self.session()?;
        let turn = {
            let mut a = self.sh.acc.lock().await;
            a.turn += 1;
            a.turn
        };
        self.sh.emit(Event::Status { state: State::Working, detail: None }).await;
        let (rpc, sh) = (self.rpc.clone(), self.sh.clone());
        let params = json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] });
        tokio::spawn(async move {
            let r = rpc.request_timeout("session/prompt", params, Duration::from_secs(30 * 60)).await;
            let (assistant, reasoning) = {
                let mut a = sh.acc.lock().await;
                (std::mem::take(&mut a.assistant), std::mem::take(&mut a.reasoning))
            };
            if !reasoning.is_empty() {
                sh.emit(Event::MessageFinal { id: format!("t{turn}"), role: Role::Reasoning, text: reasoning }).await;
            }
            if !assistant.is_empty() {
                sh.emit(Event::MessageFinal { id: format!("a{turn}"), role: Role::Assistant, text: assistant }).await;
            }
            let (ok, error) = match r {
                Ok(v) => match v["stopReason"].as_str().unwrap_or("") {
                    "end_turn" | "max_tokens" | "max_turn_requests" => (true, None),
                    other => (false, Some(other.to_string())),
                },
                Err(e) => (false, Some(e.to_string())),
            };
            sh.emit(Event::TurnFinished { ok, error }).await;
            sh.emit(Event::Status { state: State::Idle, detail: None }).await;
        });
        Ok(())
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        let p = self.sh.perms.lock().await.remove(id).ok_or_else(|| anyhow!("pedido de permissao desconhecido: {id}"))?;
        let pick = |kinds: &[&str]| -> Option<String> {
            kinds.iter().find_map(|k| p.options.iter().find(|(_, kind)| kind == k).map(|(oid, _)| oid.clone()))
        };
        let outcome = match decision {
            Decision::Approve => pick(&["allow_once", "allow_always"]),
            Decision::ApproveForSession => pick(&["allow_always", "allow_once"]),
            Decision::Deny => pick(&["reject_once", "reject_always"]),
            Decision::Cancel => None,
        };
        let result = match outcome {
            Some(option_id) => json!({ "outcome": { "outcome": "selected", "optionId": option_id } }),
            None if decision == Decision::Cancel => json!({ "outcome": { "outcome": "cancelled" } }),
            None => bail!("a CLI nao ofereceu uma opcao compativel com {decision:?} (opcoes: {:?})", p.options),
        };
        self.rpc.reply(&p.raw_id, result).await?;
        if decision == Decision::Cancel {
            self.interrupt().await?;
        }
        self.sh.emit(Event::PermissionResolved { id: id.into(), decision: decision.as_str().into() }).await;
        self.sh.emit(Event::Status { state: State::Working, detail: None }).await;
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<()> {
        let sid = self.session()?;
        self.rpc.notify_with("session/cancel", json!({ "sessionId": sid })).await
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
                let events = if method == "session/update" {
                    map_update(&params["update"], sh.acc.lock().await.turn)
                } else {
                    vec![Event::Raw { cli: sh.cli.clone(), payload: json!({ "method": method, "params": params }) }]
                };
                for ev in events {
                    if let Event::MessageDelta { role, text, .. } = &ev {
                        let mut a = sh.acc.lock().await;
                        match role {
                            Role::Reasoning => a.reasoning.push_str(text),
                            _ => a.assistant.push_str(text),
                        }
                    }
                    sh.emit(ev).await;
                }
            }
            Incoming::Request { id, method, params } => {
                if method == "session/request_permission" {
                    let key = id_key(&id);
                    let options = params["options"]
                        .as_array()
                        .map(|a| a.iter().map(|o| (s(&o["optionId"]), s(&o["kind"]))).collect())
                        .unwrap_or_default();
                    let (tool, detail) = permission_summary(&params["toolCall"]);
                    sh.perms.lock().await.insert(key.clone(), Pending { raw_id: id, options });
                    sh.emit(Event::PermissionRequested {
                        id: key,
                        tool,
                        detail,
                        options: ["approve", "approve_session", "deny", "cancel"].map(String::from).to_vec(),
                    })
                    .await;
                    sh.emit(Event::Status { state: State::WaitingPermission, detail: None }).await;
                } else {
                    sh.emit(Event::Raw { cli: sh.cli.clone(), payload: json!({ "unsupported_request": method, "params": params }) }).await;
                    let _ = rpc.reply_error(&id, -32601, "nao suportado pelo Luna spike").await;
                }
            }
            Incoming::Garbage(l) => {
                sh.emit(Event::Raw { cli: sh.cli.clone(), payload: json!({ "garbage": l }) }).await;
            }
        }
    }
    sh.emit(Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) }).await;
}

async fn stderr_loop(stderr: ChildStderr, sh: Arc<Shared>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        sh.emit(Event::Raw { cli: sh.cli.clone(), payload: json!({ "stderr": line }) }).await;
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// Texto dos blocos `content` de um tool_call (blocos `{type:"content", content:{type:"text", text}}`).
fn tool_text(content: &Value) -> Option<String> {
    let t = content
        .as_array()?
        .iter()
        .filter_map(|c| c["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (!t.is_empty()).then_some(t)
}

fn permission_summary(tool_call: &Value) -> (String, String) {
    let tool = tool_call["name"].as_str().or(tool_call["kind"].as_str()).or(tool_call["title"].as_str()).unwrap_or("ferramenta").to_string();
    let detail = tool_call["rawInput"]["command"]
        .as_str()
        .or(tool_call["rawInput"]["filePath"].as_str())
        .or(tool_call["title"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| tool_call.to_string());
    (tool, detail)
}

/// `session/update` -> eventos do Luna. Variante desconhecida vira `Raw`, nunca erro.
/// O ACP nao tem "mensagem final": o texto final e montado ao fim do turno a partir dos chunks.
pub fn map_update(u: &Value, turn: u64) -> Vec<Event> {
    let raw = || vec![Event::Raw { cli: "acp".into(), payload: u.clone() }];
    match u["sessionUpdate"].as_str().unwrap_or("") {
        "agent_message_chunk" => match u["content"]["text"].as_str() {
            Some(t) => vec![Event::MessageDelta { id: format!("a{turn}"), role: Role::Assistant, text: t.into() }],
            None => raw(),
        },
        "agent_thought_chunk" => match u["content"]["text"].as_str() {
            Some(t) => vec![Event::MessageDelta { id: format!("t{turn}"), role: Role::Reasoning, text: t.into() }],
            None => raw(),
        },
        "tool_call" => {
            let id = s(&u["toolCallId"]);
            let name = u["name"].as_str().or(u["kind"].as_str()).or(u["title"].as_str()).unwrap_or("ferramenta").to_string();
            let input = if u["rawInput"].is_null() { json!({ "title": u["title"], "kind": u["kind"] }) } else { u["rawInput"].clone() };
            let mut evs = vec![Event::ToolStarted { id: id.clone(), name, input }];
            if matches!(u["status"].as_str(), Some("completed") | Some("failed")) {
                evs.push(Event::ToolFinished { id, status: s(&u["status"]), output: tool_text(&u["content"]) });
            }
            evs
        }
        "tool_call_update" => match u["status"].as_str() {
            Some(st @ ("completed" | "failed")) => vec![Event::ToolFinished {
                id: s(&u["toolCallId"]),
                status: st.into(),
                output: tool_text(&u["content"]).or_else(|| u["rawOutput"].as_str().map(str::to_string)),
            }],
            _ => vec![],
        },
        _ => raw(),
    }
}

// Payloads sinteticos baseados no esquema ACP v1. Trocar por fixtures gravadas apos o teste real.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_viram_deltas_com_id_do_turno() {
        let ev = map_update(&json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "oi" } }), 3);
        assert_eq!(ev, vec![Event::MessageDelta { id: "a3".into(), role: Role::Assistant, text: "oi".into() }]);
        let th = map_update(&json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "hm" } }), 3);
        assert!(matches!(&th[0], Event::MessageDelta { role: Role::Reasoning, .. }));
    }

    #[test]
    fn ferramenta_inicia_e_termina() {
        let s1 = map_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls", "kind": "execute", "status": "pending", "rawInput": { "command": "ls" } }), 1);
        assert!(matches!(&s1[0], Event::ToolStarted { id, name, .. } if id == "t1" && name == "execute"));
        assert_eq!(s1.len(), 1);
        let s2 = map_update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{ "type": "content", "content": { "type": "text", "text": "a b" } }] }), 1);
        assert_eq!(s2, vec![Event::ToolFinished { id: "t1".into(), status: "completed".into(), output: Some("a b".into()) }]);
        assert!(map_update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress" }), 1).is_empty());
    }

    /// S8: variante desconhecida ou formato inesperado vira Raw, sem panico.
    #[test]
    fn desconhecido_vira_raw() {
        assert!(matches!(&map_update(&json!({ "sessionUpdate": "variante_nova" }), 1)[0], Event::Raw { .. }));
        assert!(matches!(&map_update(&Value::Null, 1)[0], Event::Raw { .. }));
        assert!(matches!(&map_update(&json!({ "sessionUpdate": "agent_message_chunk", "content": 5 }), 1)[0], Event::Raw { .. }));
    }

    #[test]
    fn resumo_do_pedido_de_permissao() {
        let (tool, detail) = permission_summary(&json!({ "kind": "execute", "title": "rm x", "rawInput": { "command": "rm x" } }));
        assert_eq!((tool.as_str(), detail.as_str()), ("execute", "rm x"));
    }
}
