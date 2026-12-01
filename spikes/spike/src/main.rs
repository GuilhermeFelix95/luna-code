//! Spike: roda uma CLI pelo adaptador e imprime os eventos do Luna, um JSON por linha.
//!
//! Uso:
//!   luna-spike <codex|claude> [--cwd DIR] [--resume REF] [--permission approve|deny|cancel]
//!                             [--raw] [--timeout SEGUNDOS] [--approval P] [--sandbox S] [--mode M] "prompt"
//!   codex : --approval untrusted|on-request|never   --sandbox read-only|workspace-write|danger-full-access
//!   claude: --mode default|acceptEdits|plan|dontAsk

mod acp;
mod adapter;
mod claude;
#[cfg(windows)]
mod client;
mod codex;
#[cfg(windows)]
mod daemon;
mod events;
#[cfg(windows)]
mod ipc;
mod rpc;

use acp::{AcpAdapter, AcpOptions};
use adapter::Adapter;
use anyhow::{bail, Result};
use claude::{ClaudeAdapter, ClaudeOptions};
use codex::{CodexAdapter, CodexOptions};
use events::{Decision, Event};
use std::time::Duration;
use tokio::sync::mpsc::Receiver;

struct Args {
    cwd: String,
    resume: Option<String>,
    approval: String,
    sandbox: String,
    mode: String,
    permission: Decision,
    raw: bool,
    timeout: u64,
    prompt: String,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args> {
    let mut a = Args {
        cwd: std::env::current_dir()?.to_string_lossy().into_owned(),
        resume: None,
        approval: "on-request".into(),
        sandbox: "workspace-write".into(),
        mode: "default".into(),
        permission: Decision::Approve,
        raw: false,
        timeout: 180,
        prompt: String::new(),
    };
    while let Some(arg) = it.next() {
        let mut val = |name: &str| it.next().ok_or_else(|| anyhow::anyhow!("{name} precisa de um valor"));
        match arg.as_str() {
            "--cwd" => a.cwd = val("--cwd")?,
            "--resume" => a.resume = Some(val("--resume")?),
            "--approval" => a.approval = val("--approval")?,
            "--sandbox" => a.sandbox = val("--sandbox")?,
            "--mode" => a.mode = val("--mode")?,
            "--timeout" => a.timeout = val("--timeout")?.parse()?,
            "--raw" => a.raw = true,
            "--permission" => {
                a.permission = match val("--permission")?.as_str() {
                    "approve" => Decision::Approve,
                    "deny" => Decision::Deny,
                    "cancel" => Decision::Cancel,
                    o => bail!("--permission invalido: {o}"),
                }
            }
            p if !p.starts_with("--") => a.prompt = p.to_string(),
            o => bail!("opcao desconhecida: {o}"),
        }
    }
    if a.prompt.is_empty() {
        bail!("faltou o prompt");
    }
    Ok(a)
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("codex") => {
            let a = parse_args(args)?;
            let opts = CodexOptions { cwd: a.cwd.clone(), approval_policy: a.approval.clone(), sandbox: a.sandbox.clone() };
            let (ad, rx) = CodexAdapter::spawn(opts).await?;
            run(ad, rx, &a).await
        }
        Some("claude") => {
            let a = parse_args(args)?;
            let (ad, rx) = ClaudeAdapter::new(ClaudeOptions { cwd: a.cwd.clone(), permission_mode: a.mode.clone() });
            run(ad, rx, &a).await
        }
        Some(name @ ("opencode" | "gemini")) => {
            let a = parse_args(args)?;
            // No Windows, o npm instala atalhos .cmd; o produto deve resolver o binario real.
            let (command, args) = match name {
                "opencode" => (if cfg!(windows) { "opencode.cmd" } else { "opencode" }, vec!["acp".to_string()]),
                _ => (if cfg!(windows) { "gemini.cmd" } else { "gemini" }, vec!["--acp".to_string()]),
            };
            let opts = AcpOptions { cli: name.into(), command: command.into(), args, cwd: a.cwd.clone() };
            let (ad, rx) = AcpAdapter::spawn(opts).await?;
            run(ad, rx, &a).await
        }
        #[cfg(windows)]
        Some("daemon") => daemon::run(args.any(|a| a == "--insecure-default-acl")).await,
        #[cfg(windows)]
        Some("client") => client::run(args.collect()).await,
        _ => bail!("uso: luna-spike <codex|claude|opencode|gemini> [opcoes] \"prompt\" | daemon | client <acl|call|watch>"),
    }
}

/// Mesmo roteiro para qualquer adaptador: sessao, prompt, eventos, permissoes automaticas ate o fim do turno.
async fn run<A: Adapter>(mut ad: A, mut rx: Receiver<Event>, a: &Args) -> Result<()> {
    let started = match &a.resume {
        Some(r) => ad.resume(r).await,
        None => ad.start().await,
    };
    if let Err(e) = started {
        // O erro real costuma estar no stderr da CLI (ex.: config invalida): mostrar antes de sair.
        while let Ok(ev) = rx.try_recv() {
            if let Event::Raw { payload, .. } = ev {
                if let Some(l) = payload["stderr"].as_str() {
                    eprintln!("[stderr da CLI] {l}");
                }
            }
        }
        ad.close().await;
        return Err(e);
    }
    ad.prompt(&a.prompt).await?;

    let deadline = tokio::time::sleep(Duration::from_secs(a.timeout));
    tokio::pin!(deadline);
    let mut result = Ok(());
    loop {
        tokio::select! {
            ev = rx.recv() => {
                let Some(ev) = ev else { result = Err(anyhow::anyhow!("canal de eventos fechado")); break };
                if a.raw || !matches!(ev, Event::Raw { .. }) {
                    println!("{}", serde_json::to_string(&ev)?);
                }
                match &ev {
                    Event::PermissionRequested { id, .. } => ad.respond_permission(id, a.permission).await?,
                    Event::TurnFinished { ok, error } => {
                        if !ok { result = Err(anyhow::anyhow!("turno falhou: {error:?}")); }
                        break;
                    }
                    _ => {}
                }
            }
            _ = &mut deadline => { result = Err(anyhow::anyhow!("timeout de {}s sem terminar o turno", a.timeout)); break }
        }
    }
    ad.close().await;
    result
}
