//! Subcomandos `luna plugin`: listar, instalar, ativar/desativar, executar acoes e ver logs.

use crate::connect;
use luna_core::plugins::PluginManager;
use luna_protocol::{
    api::method,
    plugins::{
        PluginControlEmitParams, PluginIdParams, PluginInfo, PluginInstallParams, PluginLogEntry,
        PluginLogsParams, PluginOpenPaneParams, PluginOutput, PluginPaneLaunch,
        PluginRunActionParams, PluginRunActionResult, PluginSetEnabledParams,
        PluginTerminalCommand,
    },
};
use serde_json::json;
use std::process::ExitCode;

fn plugin_usage() -> ExitCode {
    eprintln!(
        "uso:\n  luna plugin list [--json]\n  luna plugin install <owner/repo|url|pasta>\n  luna plugin remove <id>\n  luna plugin enable <id>\n  luna plugin disable <id>\n  luna plugin run <id> <acao> [--workspace DIR] [--args TEXT]\n  luna plugin pane <id> <pane> [--workspace DIR] [--args TEXT]\n  luna plugin logs [id] [--json]\n  luna plugin reload"
    );
    ExitCode::from(2)
}

pub async fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Ok(plugin_usage());
    };
    let rest = &args[1..];
    match sub {
        "list" | "ls" => cmd_list(rest).await,
        "install" | "add" => cmd_install(rest).await,
        "remove" | "rm" | "uninstall" => cmd_remove(rest).await,
        "enable" => cmd_set_enabled(rest, true).await,
        "disable" => cmd_set_enabled(rest, false).await,
        "run" => cmd_run(rest).await,
        "pane" => cmd_pane(rest).await,
        "logs" => cmd_logs(rest).await,
        "reload" => cmd_reload().await,
        _ => Ok(plugin_usage()),
    }
}

async fn try_daemon_call<P: serde::Serialize, R: serde::de::DeserializeOwned>(
    method_name: &str,
    params: P,
) -> Option<Result<R, String>> {
    let (client, _) = connect::connect(false).await.ok()?;
    let val = serde_json::to_value(params).ok()?;
    match client.call::<_, serde_json::Value>(method_name, &val).await {
        Ok(raw) => Some(serde_json::from_value(raw).map_err(|e| e.to_string())),
        Err(e) => Some(Err(e.to_string())),
    }
}

async fn cmd_list(args: &[String]) -> Result<ExitCode, String> {
    let as_json = args.iter().any(|a| a == "--json");
    let plugins: Vec<PluginInfo> = match try_daemon_call(method::PLUGIN_LIST, json!({})).await {
        Some(res) => res?,
        None => PluginManager::default().list(),
    };
    if as_json {
        println!("{}", serde_json::to_string_pretty(&plugins).map_err(|e| e.to_string())?);
        return Ok(ExitCode::SUCCESS);
    }
    if plugins.is_empty() {
        println!("Nenhum plugin instalado.");
        return Ok(ExitCode::SUCCESS);
    }
    for p in plugins {
        let status = if !p.compatible {
            "incompativel"
        } else if p.enabled {
            "ativo"
        } else {
            "desativado"
        };
        println!("{} ({}) v{} [{}] - {}", p.id, p.name, p.version, status, p.source);
        if !p.description.is_empty() {
            println!("  {}", p.description);
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn cmd_install(args: &[String]) -> Result<ExitCode, String> {
    let Some(source) = args.first() else {
        return Ok(plugin_usage());
    };
    let info: PluginInfo = match try_daemon_call(
        method::PLUGIN_INSTALL,
        PluginInstallParams { source: source.clone() },
    )
    .await
    {
        Some(res) => res?,
        None => PluginManager::default().install(source)?,
    };
    println!("Plugin instalado: {} ({}) v{}", info.id, info.name, info.version);
    Ok(ExitCode::SUCCESS)
}

async fn cmd_remove(args: &[String]) -> Result<ExitCode, String> {
    let Some(id) = args.first() else {
        return Ok(plugin_usage());
    };
    match try_daemon_call::<_, serde_json::Value>(
        method::PLUGIN_REMOVE,
        PluginIdParams { id: id.clone() },
    )
    .await
    {
        Some(res) => {
            res?;
        }
        None => PluginManager::default().remove(id)?,
    }
    println!("Plugin removido: {id}");
    Ok(ExitCode::SUCCESS)
}

async fn cmd_set_enabled(args: &[String], enabled: bool) -> Result<ExitCode, String> {
    let Some(id) = args.first() else {
        return Ok(plugin_usage());
    };
    let info: PluginInfo = match try_daemon_call(
        method::PLUGIN_SET_ENABLED,
        PluginSetEnabledParams { id: id.clone(), enabled },
    )
    .await
    {
        Some(res) => res?,
        None => PluginManager::default().set_enabled(id, enabled)?,
    };
    println!(
        "Plugin {} {}.",
        info.id,
        if info.enabled { "ativado" } else { "desativado" }
    );
    Ok(ExitCode::SUCCESS)
}

async fn cmd_run(args: &[String]) -> Result<ExitCode, String> {
    if args.len() < 2 {
        return Ok(plugin_usage());
    }
    let id = &args[0];
    let action_id = &args[1];
    let mut workspace_path = None;
    let mut extra_args = None;
    let mut i = 2;
    while i < args.len() {
        if args[i] == "--workspace" && i + 1 < args.len() {
            workspace_path = Some(args[i + 1].clone());
            i += 2;
        } else if args[i] == "--args" && i + 1 < args.len() {
            extra_args = Some(args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }

    let res: PluginRunActionResult = match try_daemon_call(
        method::PLUGIN_RUN_ACTION,
        PluginRunActionParams {
            id: id.clone(),
            action_id: action_id.clone(),
            workspace_path: workspace_path.clone(),
            args: extra_args.clone(),
        },
    )
    .await
    {
        Some(r) => r?,
        None => PluginManager::default().run_action_with_args(
            id,
            action_id,
            workspace_path.as_deref(),
            extra_args.as_deref(),
        )?,
    };
    if !res.stdout.trim().is_empty() {
        println!("{}", res.stdout.trim());
    }
    if !res.stderr.trim().is_empty() {
        eprintln!("{}", res.stderr.trim());
    }
    Ok(if res.success { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

async fn cmd_pane(args: &[String]) -> Result<ExitCode, String> {
    if args.len() < 2 {
        return Ok(plugin_usage());
    }
    let id = &args[0];
    let pane_id = &args[1];
    let mut workspace_path = None;
    let mut extra_args = None;
    let mut i = 2;
    while i < args.len() {
        if args[i] == "--workspace" && i + 1 < args.len() {
            workspace_path = Some(args[i + 1].clone());
            i += 2;
        } else if args[i] == "--args" && i + 1 < args.len() {
            extra_args = Some(args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }

    let (client, _) = connect::connect(false).await?;
    let launch: PluginPaneLaunch = client
        .call(
            method::PLUGIN_OPEN_PANE,
            &PluginOpenPaneParams {
                id: id.clone(),
                pane_id: pane_id.clone(),
                workspace_path,
                args: extra_args,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut command = vec![launch.program];
    command.extend(launch.args);
    let _: serde_json::Value = client
        .call(
            method::PLUGIN_CONTROL_EMIT,
            &PluginControlEmitParams {
                plugin_id: launch.plugin_id,
                plugin_name: launch.plugin_name,
                trigger: format!("pane:{}", launch.pane_id),
                output: PluginOutput {
                    open_terminal: Some(PluginTerminalCommand {
                        command,
                        cwd: Some(launch.cwd),
                        title: Some(launch.title),
                    }),
                    ..PluginOutput::default()
                },
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    println!("Pane `{pane_id}` aberto no Terminal da Luna.");
    Ok(ExitCode::SUCCESS)
}

async fn cmd_logs(args: &[String]) -> Result<ExitCode, String> {
    let as_json = args.iter().any(|a| a == "--json");
    let id = args.iter().find(|a| !a.starts_with('-')).cloned();
    let logs: Vec<PluginLogEntry> = match try_daemon_call(
        method::PLUGIN_LOGS,
        PluginLogsParams { id: id.clone() },
    )
    .await
    {
        Some(res) => res?,
        None => PluginManager::default().logs(id.as_deref()),
    };
    if as_json {
        println!("{}", serde_json::to_string_pretty(&logs).map_err(|e| e.to_string())?);
        return Ok(ExitCode::SUCCESS);
    }
    if logs.is_empty() {
        println!("Nenhum log de plugin registrado.");
        return Ok(ExitCode::SUCCESS);
    }
    for l in logs {
        let mark = if l.success { "OK" } else { "ERR" };
        println!("[{mark}] {} ({}) - {}", l.plugin_id, l.trigger, l.summary);
    }
    Ok(ExitCode::SUCCESS)
}

async fn cmd_reload() -> Result<ExitCode, String> {
    let plugins: Vec<PluginInfo> = match try_daemon_call(method::PLUGIN_RELOAD, json!({})).await {
        Some(res) => res?,
        None => PluginManager::default().reload(),
    };
    println!("Plugins recarregados: {}", plugins.len());
    Ok(ExitCode::SUCCESS)
}
