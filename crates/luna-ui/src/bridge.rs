//! Ponte entre a thread do GPUI e o daemon (`luna`) via `luna_ipc::Client` tipado.

use crate::models;
use luna_ipc::{client::ServerMessage, Client, Endpoint};
use luna_protocol::{
    api::{SessionCreateParams, SessionInfo},
    Decision, Event,
};
use std::{collections::HashMap, io, path::PathBuf, time::Duration};
use tokio::sync::mpsc;

pub enum BridgeCmd {
    CreateSession {
        cli: String,
        cwd: String,
        model: Option<String>,
        effort: Option<String>,
        allow_all: bool,
    },
    Prompt { session_id: String, text: String },
    Interrupt { session_id: String },
    RespondPermission { session_id: String, id: String, decision: Decision },
    CloseSession { session_id: String },
}

pub enum BridgeMsg {
    Connected { daemon_version: String, sessions: Vec<SessionInfo> },
    ModelsLoaded(HashMap<String, Vec<String>>),
    SessionCreated { session: SessionInfo },
    DaemonEvent { session_id: String, seq: u64, event: Event },
    SessionClosed { session_id: String },
    EventsLagged,
    Error(String),
}

pub fn spawn_bridge(ui_tx: async_channel::Sender<BridgeMsg>) -> mpsc::UnboundedSender<BridgeCmd> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let models_tx = ui_tx.clone();
    std::thread::Builder::new()
        .name("luna-model-discovery".into())
        .spawn(move || {
            let discovered = models::discover_all();
            let _ = models_tx.send_blocking(BridgeMsg::ModelsLoaded(discovered));
        })
        .ok();

    std::thread::Builder::new()
        .name("luna-ipc-bridge".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("falha ao iniciar runtime tokio da UI");
            rt.block_on(run_bridge(cmd_rx, ui_tx));
        })
        .expect("falha ao criar thread da ponte IPC");
    cmd_tx
}

fn endpoint() -> io::Result<Endpoint> {
    match std::env::var("LUNA_ENDPOINT_SUFFIX") {
        Ok(s) if !s.is_empty() => Endpoint::with_suffix(&s),
        _ => Endpoint::current_user(),
    }
}

fn daemon_binary() -> PathBuf {
    let exe_name = if cfg!(windows) { "luna.exe" } else { "luna" };
    if let Ok(cur) = std::env::current_exe()
        && let Some(dir) = cur.parent()
    {
        let sibling = dir.join(exe_name);
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("luna")
}

fn spawn_daemon() -> io::Result<()> {
    let mut cmd = std::process::Command::new(daemon_binary());
    cmd.arg("daemon");
    luna_ipc::process::spawn_detached(&mut cmd)
}

async fn connect_autostart() -> Result<(Client, mpsc::UnboundedReceiver<luna_ipc::client::Notification>), String> {
    let ep = endpoint().map_err(|e| e.to_string())?;
    if let Ok(c) = Client::connect(&ep).await {
        return Ok(c);
    }
    spawn_daemon().map_err(|e| format!("nao consegui iniciar o daemon: {e}"))?;
    let mut last = None;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        match Client::connect(&ep).await {
            Ok(c) => return Ok(c),
            Err(e) => last = Some(e),
        }
    }
    Err(format!(
        "o daemon nao respondeu em 10 s ({})",
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

async fn run_bridge(mut cmds: mpsc::UnboundedReceiver<BridgeCmd>, ui: async_channel::Sender<BridgeMsg>) {
    let (client, mut notifs) = match connect_autostart().await {
        Ok(c) => c,
        Err(e) => {
            let _ = ui.send(BridgeMsg::Error(e)).await;
            return;
        }
    };

    let hello = match client.hello("luna-app", env!("CARGO_PKG_VERSION")).await {
        Ok(h) => h,
        Err(e) => {
            let _ = ui.send(BridgeMsg::Error(format!("handshake falhou: {e}"))).await;
            return;
        }
    };

    let sessions = client.session_list().await.unwrap_or_default();
    for s in &sessions {
        let _ = client.events_subscribe(&s.session_id, 0).await;
    }
    let _ = ui
        .send(BridgeMsg::Connected {
            daemon_version: hello.daemon_version,
            sessions,
        })
        .await;

    loop {
        tokio::select! {
            notif = notifs.recv() => {
                let Some(notif) = notif else {
                    let _ = ui.send(BridgeMsg::Error("o daemon desconectou".into())).await;
                    break;
                };
                match notif.parse() {
                    ServerMessage::Event(e) => {
                        let _ = ui.send(BridgeMsg::DaemonEvent { session_id: e.session_id, seq: e.seq, event: e.event }).await;
                    }
                    ServerMessage::SessionClosed(c) => {
                        let _ = ui.send(BridgeMsg::SessionClosed { session_id: c.session_id }).await;
                    }
                    ServerMessage::EventsLagged(l) => {
                        let _ = client.events_subscribe(&l.session_id, l.last_seq).await;
                        let _ = ui.send(BridgeMsg::EventsLagged).await;
                    }
                    ServerMessage::Unknown(_) => {}
                }
            }
            cmd = cmds.recv() => {
                let Some(cmd) = cmd else { break };
                handle_cmd(&client, cmd, &ui).await;
            }
        }
    }
}

async fn handle_cmd(client: &Client, cmd: BridgeCmd, ui: &async_channel::Sender<BridgeMsg>) {
    match cmd {
        BridgeCmd::CreateSession { cli, cwd, model, effort, allow_all } => {
            let params = SessionCreateParams {
                cli,
                cwd,
                model,
                effort,
                permission_mode: Some(if allow_all { "allow_all" } else { "ask" }.into()),
            };
            match client.session_create_with(params).await {
                Ok(created) => {
                    let _ = client.events_subscribe(&created.session_id, 0).await;
                    let info = SessionInfo {
                        session_id: created.session_id,
                        cli: created.cli,
                        cwd: created.cwd,
                        session_ref: created.session_ref,
                        state: luna_protocol::api::SessionState::Active,
                        status: luna_protocol::State::Idle,
                        last_seq: 0,
                        turn_active: false,
                        pending_permission: None,
                    };
                    let _ = ui.send(BridgeMsg::SessionCreated { session: info }).await;
                }
                Err(e) => {
                    let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
                }
            }
        }
        BridgeCmd::Prompt { session_id, text } => {
            if let Err(e) = client.session_prompt(&session_id, &text).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::Interrupt { session_id } => {
            if let Err(e) = client.session_interrupt(&session_id).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::RespondPermission { session_id, id, decision } => {
            if let Err(e) = client.permission_respond(&session_id, &id, decision).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::CloseSession { session_id } => {
            if let Err(e) = client.session_close(&session_id).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
    }
}
