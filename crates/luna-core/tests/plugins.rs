//! Testes de integracao do motor de plugins (`PluginManager` + JSON-RPC).

mod common;

use luna_core::plugins::PluginManager;
use luna_protocol::plugins::PluginEventPayload;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("luna-plugin-test-{prefix}-{nanos}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cross_cmd(dir: &Path, file_name: &str, json_line: &str) -> String {
    std::fs::write(dir.join(file_name), json_line).unwrap();
    if cfg!(windows) {
        format!(r#"["cmd", "/C", "type", "{file_name}"]"#)
    } else {
        format!(r#"["cat", "{file_name}"]"#)
    }
}

fn write_test_plugin(dir: &Path, id: &str, platforms: &str) {
    let ping_cmd = cross_cmd(dir, "ping.json", r#"{"toast":{"title":"Ping","body":"Pong","level":"info"},"message":"pong ok"}"#);
    let turn_cmd = cross_cmd(dir, "turn.json", r#"{"toast":{"title":"Turno","body":"Concluido","level":"info"},"log":"turno ok"}"#);
    let startup_cmd = cross_cmd(dir, "startup.json", r#"{"log":"startup ok"}"#);
    let toml = format!(
        r#"id = "{id}"
name = "Plugin {id}"
version = "1.2.3"
description = "Plugin de teste"
author = "Luna"
{platforms}

[[startup]]
command = {startup_cmd}

[[events]]
on = "session.turn_completed"
command = {turn_cmd}

[[actions]]
id = "ping"
title = "Ping"
command = {ping_cmd}
"#
    );
    std::fs::write(dir.join("luna-plugin.toml"), toml).unwrap();
}

#[test]
fn instala_pasta_local_executa_acao_eventos_desativa_e_remove_sem_apagar_fonte() {
    let home = TempDir::new("home");
    let plugin_src = TempDir::new("src");
    write_test_plugin(plugin_src.path(), "meu-teste", "");

    let mgr = PluginManager::new(home.path().to_path_buf());
    assert!(mgr.list().is_empty());

    let installed = mgr.install(&plugin_src.path().to_string_lossy()).unwrap();
    assert_eq!(installed.id, "meu-teste");
    assert_eq!(installed.version, "1.2.3");
    assert!(installed.enabled);
    assert!(installed.compatible);
    assert_eq!(installed.source, "local");

    // Startup hook
    let startup_notifs = mgr.run_startup_hooks();
    assert_eq!(startup_notifs.len(), 1);
    assert_eq!(startup_notifs[0].output.log.as_deref(), Some("startup ok"));

    // Acao manual
    let act = mgr.run_action("meu-teste", "ping", Some("/tmp/ws")).unwrap();
    assert!(act.success);
    assert_eq!(act.output.as_ref().and_then(|o| o.message.as_deref()), Some("pong ok"));
    assert_eq!(
        act.output.as_ref().and_then(|o| o.toast.as_ref()).map(|t| t.body.as_str()),
        Some("Pong")
    );

    // Evento de turno
    let ev_notifs = mgr.emit_event(&PluginEventPayload {
        event: "session.turn_completed".to_string(),
        action_id: None,
        workspace_path: Some("/tmp/ws".to_string()),
        session_id: Some("s1".to_string()),
        agent: Some("codex".to_string()),
        detail: None,
        args: None,
    });
    assert_eq!(ev_notifs.len(), 1);
    assert_eq!(ev_notifs[0].trigger, "session.turn_completed");

    // Evento sem listener nao dispara nada
    let empty_ev = mgr.emit_event(&PluginEventPayload {
        event: "workspace.opened".to_string(),
        action_id: None,
        workspace_path: None,
        session_id: None,
        agent: None,
        detail: None,
        args: None,
    });
    assert!(empty_ev.is_empty());

    // Desativar bloqueia execucao
    let disabled = mgr.set_enabled("meu-teste", false).unwrap();
    assert!(!disabled.enabled);
    assert!(mgr.run_action("meu-teste", "ping", None).is_err());

    // Reativar volta a funcionar
    let reenabled = mgr.set_enabled("meu-teste", true).unwrap();
    assert!(reenabled.enabled);
    assert!(mgr.run_action("meu-teste", "ping", None).is_ok());

    // Logs registrados
    let logs = mgr.logs(Some("meu-teste"));
    assert!(logs.len() >= 3);

    // Remover plugin local vinculado NAO apaga a pasta original do usuario
    mgr.remove("meu-teste").unwrap();
    assert!(mgr.list().is_empty());
    assert!(plugin_src.path().join("luna-plugin.toml").is_file());
}

#[test]
fn descobre_plugin_em_local_plugins_e_respeita_plataforma() {
    let home = TempDir::new("discover");
    let local_dir = home.path().join("local-plugins").join("incompat");
    std::fs::create_dir_all(&local_dir).unwrap();
    write_test_plugin(&local_dir, "so-plan9", r#"platforms = ["plan9"]"#);

    let mgr = PluginManager::new(home.path().to_path_buf());
    let list = mgr.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, "so-plan9");
    assert!(!list[0].compatible);
    assert!(mgr.run_action("so-plan9", "ping", None).is_err());
}

#[test]
fn instala_via_git_e_executa_build_hook() {
    let home = TempDir::new("git-home");
    let repo = TempDir::new("git-repo");

    let build_marker = if cfg!(windows) {
        r#"["cmd", "/C", "echo built > built.txt"]"#
    } else {
        r#"["sh", "-c", "echo built > built.txt"]"#
    };
    let toml = format!(
        r#"id = "git-plugin"
name = "Git Plugin"
version = "0.2.0"

[[build]]
command = {build_marker}
"#
    );
    std::fs::write(repo.path().join("luna-plugin.toml"), toml).unwrap();

    assert!(Command::new("git").arg("init").current_dir(repo.path()).output().unwrap().status.success());
    assert!(Command::new("git").args(["config", "user.email", "test@luna.local"]).current_dir(repo.path()).output().unwrap().status.success());
    assert!(Command::new("git").args(["config", "user.name", "Luna Test"]).current_dir(repo.path()).output().unwrap().status.success());
    assert!(Command::new("git").args(["add", "."]).current_dir(repo.path()).output().unwrap().status.success());
    assert!(Command::new("git").args(["commit", "-m", "init"]).current_dir(repo.path()).output().unwrap().status.success());

    let url = format!("file://{}", repo.path().to_string_lossy().replace('\\', "/"));
    let mgr = PluginManager::new(home.path().to_path_buf());
    let info = mgr.install(&url).unwrap();
    assert_eq!(info.id, "git-plugin");
    assert!(home.path().join("plugins").join("git-plugin").join("built.txt").is_file());

    // Remover plugin gerenciado apaga a pasta clonada em ~/.luna/plugins/
    mgr.remove("git-plugin").unwrap();
    assert!(!home.path().join("plugins").join("git-plugin").exists());
}

#[test]
fn texto_comum_e_falha_de_comando_nao_derrubam_motor() {
    let home = TempDir::new("err-home");
    let src = TempDir::new("err-src");
    let plain_cmd = cross_cmd(src.path(), "plain.txt", "apenas um log sem json");
    let fail_cmd = if cfg!(windows) {
        r#"["cmd", "/C", "exit 1"]"#.to_string()
    } else {
        r#"["sh", "-c", "exit 1"]"#.to_string()
    };
    let toml = format!(
        r#"id = "edge-plugin"
name = "Edge Plugin"
version = "0.1.0"

[[actions]]
id = "plain"
title = "Plain"
command = {plain_cmd}

[[actions]]
id = "fail"
title = "Fail"
command = {fail_cmd}

[[actions]]
id = "missing"
title = "Missing"
command = ["binario-inexistente-xyz-123"]
"#
    );
    std::fs::write(src.path().join("luna-plugin.toml"), toml).unwrap();

    let mgr = PluginManager::new(home.path().to_path_buf());
    mgr.install(&src.path().to_string_lossy()).unwrap();

    let plain = mgr.run_action("edge-plugin", "plain", None).unwrap();
    assert!(plain.success);
    assert!(plain.output.is_none());
    assert!(plain.stdout.contains("apenas um log sem json"));

    let fail = mgr.run_action("edge-plugin", "fail", None).unwrap();
    assert!(!fail.success);

    assert!(mgr.run_action("edge-plugin", "missing", None).is_err());
    let logs = mgr.logs(Some("edge-plugin"));
    assert_eq!(logs.len(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daemon_ipc_e2e_instala_executa_acao_e_emite_notificacao_ao_vivo() {
    use luna_core::CoreConfig;
    use luna_ipc::client::ServerMessage;
    use luna_protocol::{
        api::method,
        plugins::{
            PluginIdParams, PluginInfo, PluginInstallParams, PluginLogEntry, PluginLogsParams,
            PluginRunActionParams, PluginRunActionResult, PluginSetEnabledParams,
        },
    };
    use serde_json::json;
    use std::time::Duration;
    use tokio::time::timeout;

    let home = TempDir::new("daemon-home");
    let src = TempDir::new("daemon-src");
    let ws_dir = TempDir::new("daemon-ws");
    write_test_plugin(src.path(), "e2e-plugin", "");

    let d = common::start_daemon_with(CoreConfig {
        plugins_home: Some(home.path().to_path_buf()),
        ..CoreConfig::default()
    })
    .await;
    let (client, mut notifs) = common::connect(&d).await;
    let _: serde_json::Value = client.call(method::STATE_SUBSCRIBE, &json!({})).await.unwrap();

    // 1. Instalar via JSON-RPC
    let info: PluginInfo = client
        .call(method::PLUGIN_INSTALL, &PluginInstallParams { source: src.path().to_string_lossy().to_string() })
        .await
        .unwrap();
    assert_eq!(info.id, "e2e-plugin");

    // 2. Listar via JSON-RPC
    let list: Vec<PluginInfo> = client.call(method::PLUGIN_LIST, &json!({})).await.unwrap();
    assert_eq!(list.len(), 1);

    // 3. Executar acao e verificar notificacao `plugin.output` ao vivo no IPC
    let act: PluginRunActionResult = client
        .call(
            method::PLUGIN_RUN_ACTION,
            &PluginRunActionParams {
                id: "e2e-plugin".to_string(),
                action_id: "ping".to_string(),
                workspace_path: Some(ws_dir.path().to_string_lossy().to_string()),
                args: None,
            },
        )
        .await
        .unwrap();
    assert!(act.success);

    let mut got_action_notif = false;
    for _ in 0..15 {
        if let Ok(Some(n)) = timeout(Duration::from_secs(2), notifs.recv()).await
            && let ServerMessage::PluginOutput(p) = n.parse()
            && p.plugin_id == "e2e-plugin"
            && p.trigger == "action:ping"
        {
            got_action_notif = true;
            break;
        }
    }
    assert!(got_action_notif, "cliente IPC deveria receber plugin.output da acao");

    // 4. Criar sessao + turno concluido deve disparar `session.turn_completed` -> plugin.output
    let created = client
        .session_create("scripted", &ws_dir.path().to_string_lossy())
        .await
        .unwrap();
    let _ = client.events_subscribe(&created.session_id, 0).await.unwrap();
    client.session_prompt(&created.session_id, "oi").await.unwrap();

    let mut got_turn_notif = false;
    for _ in 0..30 {
        if let Ok(Some(n)) = timeout(Duration::from_secs(3), notifs.recv()).await {
            match n.parse() {
                ServerMessage::Event(ev) => {
                    if let luna_protocol::Event::PermissionRequested { id, .. } = ev.event {
                        let _ = client
                            .permission_respond(&created.session_id, &id, luna_protocol::Decision::Approve)
                            .await;
                    }
                }
                ServerMessage::PluginOutput(p)
                    if p.plugin_id == "e2e-plugin" && p.trigger == "session.turn_completed" =>
                {
                    got_turn_notif = true;
                    break;
                }
                _ => {}
            }
        }
    }
    assert!(got_turn_notif, "cliente IPC deveria receber plugin.output do session.turn_completed");

    // 5. Logs, disable e remove via JSON-RPC
    let logs: Vec<PluginLogEntry> = client
        .call(method::PLUGIN_LOGS, &PluginLogsParams { id: Some("e2e-plugin".to_string()) })
        .await
        .unwrap();
    assert!(logs.len() >= 2);

    let disabled: PluginInfo = client
        .call(
            method::PLUGIN_SET_ENABLED,
            &PluginSetEnabledParams { id: "e2e-plugin".to_string(), enabled: false },
        )
        .await
        .unwrap();
    assert!(!disabled.enabled);

    let _: serde_json::Value = client
        .call(method::PLUGIN_REMOVE, &PluginIdParams { id: "e2e-plugin".to_string() })
        .await
        .unwrap();
    let list_after: Vec<PluginInfo> = client.call(method::PLUGIN_LIST, &json!({})).await.unwrap();
    assert!(list_after.is_empty());

    let _ = client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panes_commands_e_control_emit_funcionam_via_rpc() {
    use luna_core::CoreConfig;
    use luna_ipc::client::ServerMessage;
    use luna_protocol::{
        api::method,
        plugins::{
            PluginControlEmitParams, PluginInstallParams, PluginOpenPaneParams, PluginOutput,
            PluginPaneLaunch, PluginRunActionResult, PluginRunCommandParams, PluginToast,
        },
    };
    use serde_json::json;
    use std::time::Duration;
    use tokio::time::timeout;

    let home = TempDir::new("pane-home");
    let src = TempDir::new("pane-src");
    let ws = TempDir::new("pane-ws");

    let cmd_json = cross_cmd(
        src.path(),
        "cmd.json",
        r#"{"toast":{"title":"Slash","body":"Comando executado","level":"info"},"message":"slash ok"}"#,
    );
    let pane_cmd = if cfg!(windows) {
        r#"["cmd", "/C", "echo", "pane ok"]"#
    } else {
        r#"["echo", "pane ok"]"#
    };
    let toml = format!(
        r#"id = "full-plugin"
name = "Full Plugin"
version = "0.1.0"

[[panes]]
id = "term"
title = "Terminal Teste"
command = {pane_cmd}

[[commands]]
name = "rodar"
description = "Executa comando via slash"
command = {cmd_json}

[[commands]]
name = "abrir"
description = "Abre pane via slash"
pane = "term"
"#
    );
    std::fs::write(src.path().join("luna-plugin.toml"), toml).unwrap();

    let d = common::start_daemon_with(CoreConfig {
        plugins_home: Some(home.path().to_path_buf()),
        ..CoreConfig::default()
    })
    .await;
    let (client, mut notifs) = common::connect(&d).await;
    let _: serde_json::Value = client.call(method::STATE_SUBSCRIBE, &json!({})).await.unwrap();

    let _: luna_protocol::plugins::PluginInfo = client
        .call(method::PLUGIN_INSTALL, &PluginInstallParams { source: src.path().to_string_lossy().to_string() })
        .await
        .unwrap();

    // 1. plugin.open_pane resolve comando, cwd e envs
    let launch: PluginPaneLaunch = client
        .call(
            method::PLUGIN_OPEN_PANE,
            &PluginOpenPaneParams {
                id: "full-plugin".into(),
                pane_id: "term".into(),
                workspace_path: Some(ws.path().to_string_lossy().into_owned()),
                args: Some("https://example.com".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(launch.title, "Terminal Teste");
    assert!(launch.args.iter().any(|a| a == "https://example.com"));
    assert!(launch.envs.iter().any(|(k, v)| k == "LUNA_ENV" && v == "1"));

    // 2. plugin.run_command com command
    let cmd_res: PluginRunActionResult = client
        .call(
            method::PLUGIN_RUN_COMMAND,
            &PluginRunCommandParams {
                id: "full-plugin".into(),
                command_name: "/rodar".into(),
                workspace_path: None,
                args: Some("arg1".into()),
            },
        )
        .await
        .unwrap();
    assert!(cmd_res.success);
    assert_eq!(cmd_res.output.as_ref().and_then(|o| o.message.as_deref()), Some("slash ok"));

    // 3. plugin.run_command apontando para pane devolve open_terminal
    let pane_slash: PluginRunActionResult = client
        .call(
            method::PLUGIN_RUN_COMMAND,
            &PluginRunCommandParams {
                id: "full-plugin".into(),
                command_name: "abrir".into(),
                workspace_path: None,
                args: None,
            },
        )
        .await
        .unwrap();
    assert!(pane_slash.output.as_ref().and_then(|o| o.open_terminal.as_ref()).is_some());

    // 4. plugin.control_emit entrega toast ao vivo para a UI
    let _: serde_json::Value = client
        .call(
            method::PLUGIN_CONTROL_EMIT,
            &PluginControlEmitParams {
                plugin_id: "full-plugin".into(),
                plugin_name: "Full Plugin".into(),
                trigger: "cli:notify".into(),
                output: PluginOutput {
                    toast: Some(PluginToast {
                        title: "Aviso".into(),
                        body: "Via CLI".into(),
                        level: "info".into(),
                    }),
                    ..PluginOutput::default()
                },
            },
        )
        .await
        .unwrap();

    let mut got_cli_toast = false;
    for _ in 0..15 {
        if let Ok(Some(n)) = timeout(Duration::from_secs(2), notifs.recv()).await
            && let ServerMessage::PluginOutput(p) = n.parse()
            && p.trigger == "cli:notify"
        {
            got_cli_toast = true;
            break;
        }
    }
    assert!(got_cli_toast);
    let _ = client.shutdown().await;
}

