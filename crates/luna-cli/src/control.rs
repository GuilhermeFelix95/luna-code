//! Comandos de controle da Luna para plugins e scripts (`luna notify`, `luna visual`,
//! `luna terminal`, `luna workspace`), no mesmo espirito da CLI do Herdr.

use crate::connect;
use luna_protocol::{
    api::{method, WorkspaceListParams, WorkspaceListResult, WorkspaceOpenParams, WorkspaceResult},
    plugins::{
        PluginControlEmitParams, PluginOutput, PluginTerminalCommand, PluginToast, PluginVisual,
    },
};
use std::process::ExitCode;

pub async fn run_notify(args: Vec<String>) -> Result<ExitCode, String> {
    if args.is_empty() {
        eprintln!("uso: luna notify <titulo> [corpo] [--level info|warning|error]");
        return Ok(ExitCode::from(2));
    }
    let mut level = "info".to_string();
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--level" && i + 1 < args.len() {
            level = args[i + 1].clone();
            i += 2;
        } else {
            positional.push(args[i].clone());
            i += 1;
        }
    }
    let Some(title) = positional.first().cloned() else {
        return Ok(ExitCode::from(2));
    };
    let body = positional.get(1).cloned().unwrap_or_default();

    let (client, _) = connect::connect(false).await?;
    let plugin_id = std::env::var("LUNA_PLUGIN_ID").unwrap_or_else(|_| "luna-cli".to_string());
    let params = PluginControlEmitParams {
        plugin_id,
        plugin_name: "Luna CLI".to_string(),
        trigger: "cli:notify".to_string(),
        output: PluginOutput {
            toast: Some(PluginToast { title, body, level }),
            ..PluginOutput::default()
        },
    };
    let _: serde_json::Value = client
        .call(method::PLUGIN_CONTROL_EMIT, &params)
        .await
        .map_err(|e| e.to_string())?;
    Ok(ExitCode::SUCCESS)
}

pub async fn run_visual(args: Vec<String>) -> Result<ExitCode, String> {
    if args.len() < 3 {
        eprintln!("uso: luna visual <html|markdown> <titulo> <conteudo-ou-arquivo>");
        return Ok(ExitCode::from(2));
    }
    let kind = args[0].clone();
    let title = args[1].clone();
    let raw_or_path = args[2].clone();
    let content = if std::path::Path::new(&raw_or_path).is_file() {
        std::fs::read_to_string(&raw_or_path)
            .map_err(|e| format!("nao consegui ler {raw_or_path}: {e}"))?
    } else {
        raw_or_path
    };

    let (client, _) = connect::connect(false).await?;
    let plugin_id = std::env::var("LUNA_PLUGIN_ID").unwrap_or_else(|_| "luna-cli".to_string());
    let params = PluginControlEmitParams {
        plugin_id,
        plugin_name: "Luna CLI".to_string(),
        trigger: "cli:visual".to_string(),
        output: PluginOutput {
            visual: Some(PluginVisual { title, kind, content }),
            ..PluginOutput::default()
        },
    };
    let _: serde_json::Value = client
        .call(method::PLUGIN_CONTROL_EMIT, &params)
        .await
        .map_err(|e| e.to_string())?;
    Ok(ExitCode::SUCCESS)
}

pub async fn run_terminal(args: Vec<String>) -> Result<ExitCode, String> {
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("uso: luna terminal open <comando...> [--cwd DIR] [--title TITULO]");
        return Ok(ExitCode::from(2));
    };
    if sub != "open" {
        eprintln!("uso: luna terminal open <comando...> [--cwd DIR] [--title TITULO]");
        return Ok(ExitCode::from(2));
    }
    let mut cwd = None;
    let mut title = None;
    let mut command = Vec::new();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--cwd" && i + 1 < args.len() {
            cwd = Some(args[i + 1].clone());
            i += 2;
        } else if args[i] == "--title" && i + 1 < args.len() {
            title = Some(args[i + 1].clone());
            i += 2;
        } else {
            command.push(args[i].clone());
            i += 1;
        }
    }
    if command.is_empty() {
        eprintln!("informe o comando a executar no terminal");
        return Ok(ExitCode::from(2));
    }

    let (client, _) = connect::connect(false).await?;
    let plugin_id = std::env::var("LUNA_PLUGIN_ID").unwrap_or_else(|_| "luna-cli".to_string());
    let params = PluginControlEmitParams {
        plugin_id,
        plugin_name: "Luna CLI".to_string(),
        trigger: "cli:terminal".to_string(),
        output: PluginOutput {
            open_terminal: Some(PluginTerminalCommand { command, cwd, title }),
            ..PluginOutput::default()
        },
    };
    let _: serde_json::Value = client
        .call(method::PLUGIN_CONTROL_EMIT, &params)
        .await
        .map_err(|e| e.to_string())?;
    Ok(ExitCode::SUCCESS)
}

pub async fn run_workspace(args: Vec<String>) -> Result<ExitCode, String> {
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("uso:\n  luna workspace list [--json]\n  luna workspace open <DIR>");
        return Ok(ExitCode::from(2));
    };
    let (client, _) = connect::connect(false).await?;
    match sub {
        "list" | "ls" => {
            let as_json = args.iter().any(|a| a == "--json");
            let res: WorkspaceListResult = client
                .call(method::WORKSPACE_LIST, &WorkspaceListParams { include_closed: false })
                .await
                .map_err(|e| e.to_string())?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?);
            } else if res.workspaces.is_empty() {
                println!("Nenhum workspace aberto.");
            } else {
                for w in res.workspaces {
                    let active = if res.active_workspace_id.as_deref() == Some(&w.workspace_id) {
                        "*"
                    } else {
                        " "
                    };
                    println!("{active} {} ({}) - {}", w.workspace_id, w.name, w.path);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "open" => {
            let Some(path) = args.get(1) else {
                eprintln!("uso: luna workspace open <DIR>");
                return Ok(ExitCode::from(2));
            };
            let res: WorkspaceResult = client
                .call(method::WORKSPACE_OPEN, &WorkspaceOpenParams { path: path.clone() })
                .await
                .map_err(|e| e.to_string())?;
            println!("Workspace aberto: {} ({})", res.workspace.name, res.workspace.path);
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprintln!("uso:\n  luna workspace list [--json]\n  luna workspace open <DIR>");
            Ok(ExitCode::from(2))
        }
    }
}
