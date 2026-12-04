//! `luna`: daemon e CLI headless. A UI e outro executavel (`luna-app`), para o daemon continuar leve.
//!
//!   luna daemon                       inicia o daemon (normalmente sobe sozinho no primeiro `run`)
//!   luna status                       mostra o daemon e as sessoes
//!   luna shutdown                     encerra o daemon
//!   luna run --cli <cli> [--cwd DIR] [--permission approve|deny|ask] [--raw] [--keep] "prompt"
//!   luna run --session <id> [--history] [--permission ...] "prompt"   (continua uma sessao mantida com --keep)
//!   luna --version
//!
//! `LUNA_ENDPOINT_SUFFIX` seleciona outra instancia do daemon (testes e perfis).

mod computer;
mod connect;
mod control;
mod plugins;
mod run;

use luna_core::{Core, CoreConfig, DefaultFactory};
use luna_ipc::Listener;
use std::{path::PathBuf, process::ExitCode};

fn usage() -> ExitCode {
    eprintln!("uso:\n  luna daemon\n  luna status\n  luna shutdown\n  luna run --cli <opencode|antigravity|claude|codex> [--cwd DIR] [--permission approve|deny|ask] [--raw] [--keep] \"prompt\"\n  luna computer <comando> [opcoes] [--json]\n  luna plugin <list|install|remove|enable|disable|run|pane|logs|reload>\n  luna notify <titulo> [corpo] [--level info|warning|error]\n  luna visual <html|markdown> <titulo> <conteudo-ou-arquivo>\n  luna terminal open <comando...> [--cwd DIR] [--title TITULO]\n  luna workspace <list|open>\n  luna mcp\n  luna --version");
    ExitCode::from(2)
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("--version") | Some("-V") => {
            println!("luna {} (protocolo v{})", env!("CARGO_PKG_VERSION"), luna_protocol::PROTOCOL_VERSION);
            return ExitCode::SUCCESS;
        }
        Some("daemon") => daemon().await,
        Some("status") => status().await,
        Some("shutdown") => shutdown().await,
        Some("run") => run::run(args.collect()).await,
        Some("computer") => computer::run(args.collect()).await,
        Some("plugin") => plugins::run(args.collect()).await,
        Some("notify") => control::run_notify(args.collect()).await,
        Some("visual") => control::run_visual(args.collect()).await,
        Some("terminal") => control::run_terminal(args.collect()).await,
        Some("workspace") => control::run_workspace(args.collect()).await,
        Some("mcp") => computer::mcp::run().await,
        _ => return usage(),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("luna: {e}");
            ExitCode::FAILURE
        }
    }
}

fn db_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    }?;
    let name = match std::env::var("LUNA_ENDPOINT_SUFFIX") {
        Ok(s) if !s.is_empty() => format!("luna-{s}.db"),
        _ if cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1") => {
            "luna-dev.db".to_string()
        }
        _ => "luna.db".to_string(),
    };
    Some(base.join("luna").join(name))
}

async fn daemon() -> Result<ExitCode, String> {
    let endpoint = connect::endpoint().map_err(|e| e.to_string())?;
    let listener = Listener::bind(&endpoint).map_err(|e| format!("nao consegui iniciar o daemon: {e}"))?;
    eprintln!("luna daemon: pid {} ouvindo em {}", std::process::id(), endpoint.as_str());
    let core = Core::with_config(DefaultFactory, CoreConfig { db_path: db_path(), ..CoreConfig::default() });
    core.set_computer_handler(std::sync::Arc::new(computer::exec_command));
    let on_signal = core.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            on_signal.request_shutdown();
        }
    });
    luna_core::serve(core, listener).await.map_err(|e| format!("erro no servidor: {e}"))?;
    eprintln!("luna daemon: encerrado");
    Ok(ExitCode::SUCCESS)
}

async fn status() -> Result<ExitCode, String> {
    let (client, _notifications) = connect::connect(false).await?;
    let hello = client.hello("luna-cli", env!("CARGO_PKG_VERSION")).await.map_err(|e| e.to_string())?;
    println!("daemon {} (pid {}, protocolo v{}), {} sessao(oes)", hello.daemon_version, hello.pid, hello.protocol_version, hello.sessions);
    for s in client.session_list().await.map_err(|e| e.to_string())? {
        println!(
            "  {}  {}  {:?}  turno={}  eventos={}  {}",
            s.session_id,
            s.cli,
            s.status,
            if s.turn_active { "sim" } else { "nao" },
            s.last_seq,
            s.cwd
        );
    }
    Ok(ExitCode::SUCCESS)
}

async fn shutdown() -> Result<ExitCode, String> {
    let (client, _notifications) = connect::connect(false).await?;
    client.shutdown().await.map_err(|e| e.to_string())?;
    println!("daemon encerrando");
    Ok(ExitCode::SUCCESS)
}
