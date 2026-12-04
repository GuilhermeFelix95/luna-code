//! Ponte entre a thread do GPUI e o daemon (`luna`) via `luna_ipc::Client` tipado.

use crate::models::CliErrorInfo;
use luna_ipc::{
    client::{CallError, ServerMessage},
    Client, Endpoint,
};
use luna_protocol::{
    api::{
        error_code, method, ModelInfo, QuestionAnswer, QuestionRespondOutcome, SessionCreateParams, SessionInfo, WorkspaceInfo,
        WorkspaceUpdateParams,
    },
    plugins::{
        PluginIdParams, PluginInfo, PluginInstallParams, PluginLogEntry, PluginLogsParams,
        PluginOpenPaneParams, PluginOutputNotification, PluginPaneLaunch, PluginRunActionParams,
        PluginRunActionResult, PluginRunCommandParams, PluginSetEnabledParams,
    },
    Decision, Event,
};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::mpsc;

pub const CLIS: [&str; 4] = ["claude", "codex", "opencode", "antigravity"];

pub enum BridgeCmd {
    OpenWorkspace { path: String },
    SelectWorkspace { workspace_id: String },
    CloseWorkspace { workspace_id: String },
    SelectSessionTab { workspace_id: String, session_id: String },
    CreateSession { cli: String, cwd: String, workspace_id: Option<String> },
    ResumeSession { session_id: String, cli: String, cwd: String, session_ref: String },
    LoadModels { cli: String, refresh: bool },
    SetModel { session_id: String, model: String, effort: Option<String> },
    SetPermissionMode { session_id: String, mode: String },
    RenameSession { session_id: String, title: String },
    Prompt { session_id: String, text: String },
    Interrupt { session_id: String },
    RespondPermission {
        session_id: String,
        id: String,
        decision: Decision,
    },
    /// `answers` vazio em `Dismissed`; uma entrada por pergunta em `Answered`.
    RespondQuestion {
        session_id: String,
        id: String,
        outcome: QuestionRespondOutcome,
        answers: Vec<QuestionAnswer>,
    },
    CloseSession { session_id: String },
    ClearSession { session_id: String },
    TransferSession {
        session_id: String,
        cli: String,
        model: Option<String>,
        effort: Option<String>,
        note: Option<String>,
    },
    ListPlugins,
    ReloadPlugins,
    InstallPlugin { source: String },
    RemovePlugin { id: String },
    SetPluginEnabled { id: String, enabled: bool },
    RunPluginAction {
        id: String,
        action_id: String,
        workspace_path: Option<String>,
    },
    OpenPluginPane {
        id: String,
        pane_id: String,
        workspace_path: Option<String>,
        args: Option<String>,
    },
    RunPluginCommand {
        id: String,
        command_name: String,
        workspace_path: Option<String>,
        args: Option<String>,
    },
    LoadPluginLogs { id: Option<String> },
}

pub enum BridgeMsg {
    Connected {
        daemon_version: String,
        workspaces: Vec<WorkspaceInfo>,
        active_workspace_id: Option<String>,
        sessions: Vec<SessionInfo>,
    },
    ModelsLoaded {
        cli: String,
        result: Result<Vec<ModelInfo>, CliErrorInfo>,
    },
    /// `sessions`: sessões do workspace no daemon (reabrir pasta devolve as que ela tinha, `inactive`).
    WorkspaceOpened {
        workspace: WorkspaceInfo,
        sessions: Vec<SessionInfo>,
    },
    /// `workspace.open` ou a listagem de sessões falhou: libera o pedido de abertura pendente.
    WorkspaceOpenFailed {
        error: String,
    },
    WorkspaceClosed {
        workspace_id: String,
    },
    SessionCreated {
        session: SessionInfo,
    },
    CreateSessionFailed {
        error: CliErrorInfo,
    },
    SessionResumedNative {
        session: SessionInfo,
    },
    SessionResumedPlanB {
        old_session_id: String,
        new_session: SessionInfo,
    },
    ResumeFailed {
        session_id: String,
        error: CliErrorInfo,
    },
    DaemonEvent {
        session_id: String,
        seq: Option<u64>,
        event: Event,
    },
    SessionClosed {
        session_id: String,
    },
    SessionCleared {
        session_id: String,
        session_ref: String,
    },
    SessionTransferred {
        new_session: SessionInfo,
    },
    TransferFailed {
        error: String,
    },
    EventsLagged,
    ComputerControl {
        active: bool,
    },
    PluginsLoaded(Vec<PluginInfo>),
    PluginInstalled(Result<PluginInfo, String>),
    PluginRemoved { id: String, result: Result<(), String> },
    PluginActionFinished(Result<PluginRunActionResult, String>),
    PluginPaneReady(Result<PluginPaneLaunch, String>),
    PluginLogsLoaded(Vec<PluginLogEntry>),
    PluginOutput(PluginOutputNotification),
    /// `question.respond` falhou: destrava o envio da pergunta (respostas mantidas) e mostra o erro no banner.
    QuestionRespondFailed {
        session_id: String,
        id: String,
        error: String,
    },
    PromptTurnBusy {
        session_id: String,
        text: String,
    },
    PromptFailed {
        session_id: String,
        error: String,
    },
    Error(String),
}

pub fn spawn_bridge(ui_tx: async_channel::Sender<BridgeMsg>) -> mpsc::UnboundedSender<BridgeCmd> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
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
        _ if cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1") => {
            Endpoint::with_suffix("dev")
        }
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

/// Assina primeiro o historico de sessoes anteriores (plano B) e depois as sessoes atuais.
async fn assina_sessoes(client: &Client, sessions: &[SessionInfo]) {
    for s in sessions {
        if let Some(prev) = &s.previous_session_id {
            let _ = client.events_subscribe(prev, 0).await;
        }
    }
    for s in sessions {
        let _ = client.events_subscribe(&s.session_id, 0).await;
    }
}

async fn run_bridge(mut cmds: mpsc::UnboundedReceiver<BridgeCmd>, ui: async_channel::Sender<BridgeMsg>) {
    let (client, mut notifs) = match connect_autostart().await {
        Ok(c) => c,
        Err(e) => {
            let _ = ui.send(BridgeMsg::Error(e)).await;
            return;
        }
    };
    let client = Arc::new(client);

    let hello = match client.hello("luna-app", env!("CARGO_PKG_VERSION")).await {
        Ok(h) => h,
        Err(e) => {
            let _ = ui.send(BridgeMsg::Error(format!("handshake falhou: {e}"))).await;
            return;
        }
    };

    let _ = client.state_subscribe().await;

    let ws_list = client.workspace_list(false).await.unwrap_or(luna_protocol::api::WorkspaceListResult {
        workspaces: Vec::new(),
        active_workspace_id: None,
    });
    let sessions = client.session_list().await.unwrap_or_default();

    assina_sessoes(&client, &sessions).await;

    let mut startup_clis: Vec<String> = sessions.iter().map(|s| s.cli.clone()).collect();
    startup_clis.sort();
    startup_clis.dedup();

    let _ = ui
        .send(BridgeMsg::Connected {
            daemon_version: hello.daemon_version,
            workspaces: ws_list.workspaces,
            active_workspace_id: ws_list.active_workspace_id,
            sessions,
        })
        .await;

    for cli in startup_clis {
        spawn_models_query(client.clone(), cli, false, ui.clone());
    }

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
                    ServerMessage::ComputerControl(c) => {
                        let _ = ui.send(BridgeMsg::ComputerControl { active: c.active }).await;
                    }
                    ServerMessage::PluginOutput(p) => {
                        let _ = ui.send(BridgeMsg::PluginOutput(p)).await;
                    }
                    ServerMessage::Unknown(_) => {}
                }
            }
            cmd = cmds.recv() => {
                let Some(cmd) = cmd else { break };
                tokio::spawn(handle_cmd(client.clone(), cmd, ui.clone()));
            }
        }
    }
}

fn spawn_models_query(client: Arc<Client>, cli: String, refresh: bool, ui: async_channel::Sender<BridgeMsg>) {
    tokio::spawn(async move {
        let result = client
            .models_list(&cli, None, refresh)
            .await
            .map_err(|e| CliErrorInfo::from_call_error(&e));
        let _ = ui.send(BridgeMsg::ModelsLoaded { cli, result }).await;
    });
}

async fn handle_cmd(client: Arc<Client>, cmd: BridgeCmd, ui: async_channel::Sender<BridgeMsg>) {
    match cmd {
        BridgeCmd::OpenWorkspace { path } => match client.workspace_open(&path).await {
            Ok(ws) => {
                let _ = client
                    .workspace_update(WorkspaceUpdateParams {
                        workspace_id: ws.workspace_id.clone(),
                        active: Some(true),
                        position: None,
                        active_session_id: None,
                        session_order: None,
                        history_enabled: None,
                    })
                    .await;
                match client.session_list_in(Some(&ws.workspace_id)).await {
                    Ok(sessions) => {
                        assina_sessoes(&client, &sessions).await;
                        let _ = ui.send(BridgeMsg::WorkspaceOpened { workspace: ws, sessions }).await;
                    }
                    Err(e) => {
                        let error = format!("nao consegui carregar as sessoes do projeto: {e}");
                        let _ = ui.send(BridgeMsg::WorkspaceOpenFailed { error }).await;
                    }
                }
            }
            Err(e) => {
                let _ = ui.send(BridgeMsg::WorkspaceOpenFailed { error: e.to_string() }).await;
            }
        },
        BridgeCmd::SelectWorkspace { workspace_id } => {
            let _ = client
                .workspace_update(WorkspaceUpdateParams {
                    workspace_id,
                    active: Some(true),
                    position: None,
                    active_session_id: None,
                    session_order: None,
                    history_enabled: None,
                })
                .await;
        }
        BridgeCmd::CloseWorkspace { workspace_id } => match client.workspace_close(&workspace_id).await {
            Ok(()) => {
                let _ = ui.send(BridgeMsg::WorkspaceClosed { workspace_id }).await;
            }
            Err(e) => {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        },
        BridgeCmd::SelectSessionTab { workspace_id, session_id } => {
            let _ = client
                .workspace_update(WorkspaceUpdateParams {
                    workspace_id,
                    active: None,
                    position: None,
                    active_session_id: Some(Some(session_id)),
                    session_order: None,
                    history_enabled: None,
                })
                .await;
        }
        BridgeCmd::CreateSession { cli, cwd, workspace_id } => {
            tokio::spawn(async move {
                let params = SessionCreateParams {
                    cli: cli.clone(),
                    cwd,
                    workspace_id,
                    model: None,
                    effort: None,
                    permission_mode: None,
                    worktree: false,
                };
                match client.session_create_with(params).await {
                    Ok(created) => {
                        let _ = client.events_subscribe(&created.session_id, 0).await;
                        let info = client
                            .session_list_in(Some(&created.workspace_id))
                            .await
                            .ok()
                            .and_then(|list| list.into_iter().find(|s| s.session_id == created.session_id))
                            .unwrap_or_else(|| SessionInfo {
                                session_id: created.session_id,
                                workspace_id: created.workspace_id,
                                cli: created.cli,
                                cwd: created.cwd,
                                worktree_path: created.worktree_path,
                                session_ref: created.session_ref,
                                state: luna_protocol::api::SessionState::Active,
                                status: Some(luna_protocol::State::Idle),
                                position: 0,
                                title: None,
                                model: None,
                                effort: None,
                                permission_mode: "allow_all".into(),
                                previous_session_id: None,
                                last_seq: 0,
                                turn_active: false,
                                pending_permission: None,
                                pending_question: None,
                            });
                        let _ = ui.send(BridgeMsg::SessionCreated { session: info }).await;
                    }
                    Err(e) => {
                        let _ = ui
                            .send(BridgeMsg::CreateSessionFailed {
                                error: CliErrorInfo::from_call_error(&e),
                            })
                            .await;
                    }
                }
            });
        }
        BridgeCmd::ResumeSession { session_id, cli, cwd, session_ref } => {
            tokio::spawn(async move {
                match client.session_resume(&cli, &cwd, &session_ref).await {
                    Ok(resumed) => {
                        let info = client
                            .session_list_in(Some(&resumed.workspace_id))
                            .await
                            .ok()
                            .and_then(|list| list.into_iter().find(|s| s.session_id == resumed.session_id))
                            .unwrap_or_else(|| SessionInfo {
                                session_id: resumed.session_id.clone(),
                                workspace_id: resumed.workspace_id.clone(),
                                cli: resumed.cli.clone(),
                                cwd: resumed.cwd.clone(),
                                worktree_path: resumed.worktree_path.clone(),
                                session_ref: resumed.session_ref.clone(),
                                state: luna_protocol::api::SessionState::Active,
                                status: Some(luna_protocol::State::Idle),
                                position: 0,
                                title: None,
                                model: None,
                                effort: None,
                                permission_mode: "allow_all".into(),
                                previous_session_id: resumed.previous_session_id.clone(),
                                last_seq: 0,
                                turn_active: false,
                                pending_permission: None,
                                pending_question: None,
                            });
                        let _ = client.events_subscribe(&resumed.session_id, 0).await;
                        if resumed.previous_session_id.is_some() {
                            let _ = ui
                                .send(BridgeMsg::SessionResumedPlanB {
                                    old_session_id: session_id,
                                    new_session: info,
                                })
                                .await;
                        } else {
                            let _ = ui.send(BridgeMsg::SessionResumedNative { session: info }).await;
                        }
                    }
                    Err(e) => {
                        let _ = ui
                            .send(BridgeMsg::ResumeFailed {
                                session_id,
                                error: CliErrorInfo::from_call_error(&e),
                            })
                            .await;
                    }
                }
            });
        }
        BridgeCmd::LoadModels { cli, refresh } => {
            spawn_models_query(client, cli, refresh, ui);
        }
        BridgeCmd::SetModel { session_id, model, effort } => {
            if let Err(e) = client.session_set_model(&session_id, &model, effort.as_deref()).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::SetPermissionMode { session_id, mode } => {
            if let Err(e) = client.session_set_permission_mode(&session_id, &mode).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::RenameSession { session_id, title } => {
            if let Err(e) = client.session_rename(&session_id, &title).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::Prompt { session_id, text } => {
            if let Err(e) = client.session_prompt(&session_id, &text).await {
                if matches!(&e, CallError::Rpc(r) if r.code == error_code::TURN_IN_PROGRESS) {
                    let _ = ui.send(BridgeMsg::PromptTurnBusy { session_id, text }).await;
                } else {
                    let _ = ui.send(BridgeMsg::PromptFailed { session_id, error: e.to_string() }).await;
                }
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
        BridgeCmd::RespondQuestion { session_id, id, outcome, answers } => {
            if let Err(e) = client.question_respond(&session_id, &id, outcome, answers).await {
                let _ = ui.send(BridgeMsg::QuestionRespondFailed { session_id, id, error: e.to_string() }).await;
            }
        }
        BridgeCmd::CloseSession { session_id } => {
            if let Err(e) = client.session_close(&session_id).await {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        }
        BridgeCmd::ClearSession { session_id } => match client.session_clear(&session_id).await {
            Ok(session_ref) => {
                let _ = ui.send(BridgeMsg::SessionCleared { session_id, session_ref }).await;
            }
            Err(e) => {
                let _ = ui.send(BridgeMsg::Error(e.to_string())).await;
            }
        },
        BridgeCmd::TransferSession { session_id, cli, model, effort, note } => {
            let params = luna_protocol::api::SessionTransferParams {
                session_id: session_id.clone(),
                cli: cli.clone(),
                model: model.clone(),
                effort: effort.clone(),
                note,
            };
            match client.session_transfer(params).await {
                Ok(resumed) => {
                    let info = client
                        .session_list_in(Some(&resumed.workspace_id))
                        .await
                        .ok()
                        .and_then(|list| list.into_iter().find(|s| s.session_id == resumed.session_id))
                        .unwrap_or_else(|| SessionInfo {
                            session_id: resumed.session_id.clone(),
                            workspace_id: resumed.workspace_id.clone(),
                            cli: resumed.cli.clone(),
                            cwd: resumed.cwd.clone(),
                            worktree_path: resumed.worktree_path.clone(),
                            session_ref: resumed.session_ref.clone(),
                            state: luna_protocol::api::SessionState::Active,
                            status: Some(luna_protocol::State::Working),
                            position: 0,
                            title: None,
                            model,
                            effort,
                            permission_mode: "allow_all".into(),
                            previous_session_id: resumed.previous_session_id.clone(),
                            last_seq: 0,
                            turn_active: true,
                            pending_permission: None,
                            pending_question: None,
                        });
                    let _ = client.events_subscribe(&resumed.session_id, 0).await;
                    let _ = ui
                        .send(BridgeMsg::SessionTransferred {
                            new_session: info,
                        })
                        .await;
                }
                Err(e) => {
                    let _ = ui.send(BridgeMsg::TransferFailed { error: e.to_string() }).await;
                }
            }
        }
        BridgeCmd::ListPlugins => {
            if let Ok(list) = client.call::<_, Vec<PluginInfo>>(method::PLUGIN_LIST, &serde_json::json!({})).await {
                let _ = ui.send(BridgeMsg::PluginsLoaded(list)).await;
            }
        }
        BridgeCmd::ReloadPlugins => {
            if let Ok(list) = client.call::<_, Vec<PluginInfo>>(method::PLUGIN_RELOAD, &serde_json::json!({})).await {
                let _ = ui.send(BridgeMsg::PluginsLoaded(list)).await;
            }
        }
        BridgeCmd::InstallPlugin { source } => {
            let res = client
                .call::<_, PluginInfo>(method::PLUGIN_INSTALL, &PluginInstallParams { source })
                .await
                .map_err(|e| e.to_string());
            let ok = res.is_ok();
            let _ = ui.send(BridgeMsg::PluginInstalled(res)).await;
            if ok
                && let Ok(list) = client.call::<_, Vec<PluginInfo>>(method::PLUGIN_LIST, &serde_json::json!({})).await
            {
                let _ = ui.send(BridgeMsg::PluginsLoaded(list)).await;
            }
        }
        BridgeCmd::RemovePlugin { id } => {
            let res = client
                .call::<_, serde_json::Value>(method::PLUGIN_REMOVE, &PluginIdParams { id: id.clone() })
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let ok = res.is_ok();
            let _ = ui.send(BridgeMsg::PluginRemoved { id, result: res }).await;
            if ok
                && let Ok(list) = client.call::<_, Vec<PluginInfo>>(method::PLUGIN_LIST, &serde_json::json!({})).await
            {
                let _ = ui.send(BridgeMsg::PluginsLoaded(list)).await;
            }
        }
        BridgeCmd::SetPluginEnabled { id, enabled } => {
            if client
                .call::<_, PluginInfo>(method::PLUGIN_SET_ENABLED, &PluginSetEnabledParams { id, enabled })
                .await
                .is_ok()
                && let Ok(list) = client.call::<_, Vec<PluginInfo>>(method::PLUGIN_LIST, &serde_json::json!({})).await
            {
                let _ = ui.send(BridgeMsg::PluginsLoaded(list)).await;
            }
        }
        BridgeCmd::RunPluginAction { id, action_id, workspace_path } => {
            let res = client
                .call::<_, PluginRunActionResult>(
                    method::PLUGIN_RUN_ACTION,
                    &PluginRunActionParams { id, action_id, workspace_path, args: None },
                )
                .await
                .map_err(|e| e.to_string());
            let _ = ui.send(BridgeMsg::PluginActionFinished(res)).await;
        }
        BridgeCmd::OpenPluginPane { id, pane_id, workspace_path, args } => {
            let res = client
                .call::<_, PluginPaneLaunch>(
                    method::PLUGIN_OPEN_PANE,
                    &PluginOpenPaneParams { id, pane_id, workspace_path, args },
                )
                .await
                .map_err(|e| e.to_string());
            let _ = ui.send(BridgeMsg::PluginPaneReady(res)).await;
        }
        BridgeCmd::RunPluginCommand { id, command_name, workspace_path, args } => {
            let res = client
                .call::<_, PluginRunActionResult>(
                    method::PLUGIN_RUN_COMMAND,
                    &PluginRunCommandParams { id, command_name, workspace_path, args },
                )
                .await
                .map_err(|e| e.to_string());
            let _ = ui.send(BridgeMsg::PluginActionFinished(res)).await;
        }
        BridgeCmd::LoadPluginLogs { id } => {
            if let Ok(logs) = client
                .call::<_, Vec<PluginLogEntry>>(method::PLUGIN_LOGS, &PluginLogsParams { id })
                .await
            {
                let _ = ui.send(BridgeMsg::PluginLogsLoaded(logs)).await;
            }
        }
    }
}
