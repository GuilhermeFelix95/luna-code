//! Roda uma sessao ACP ao vivo e imprime os eventos do Luna (um JSON por linha). Serve para testar
//! uma CLI de verdade e para gravar fixtures com `--record`.
//!
//!   cargo run -p luna-adapters --example acp_session -- --cli opencode --cwd <pasta> \
//!       --prompt "texto" [--model ID] [--effort LEVEL] [--permission approve|deny|cancel] [--resume REF] [--record arquivo.jsonl] [--raw]

use luna_adapters::{AcpAdapter, AcpOptions, Adapter};
use luna_protocol::{Decision, Event};
use std::{path::PathBuf, time::Duration};

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cwd = PathBuf::from(arg("--cwd").ok_or("faltou --cwd")?);
    let prompt = arg("--prompt").ok_or("faltou --prompt")?;
    let mut opts = match arg("--cli").as_deref() {
        Some("antigravity") => AcpOptions::antigravity(cwd),
        _ => AcpOptions::opencode(cwd),
    };
    opts.model = arg("--model");
    opts.effort = arg("--effort");
    opts.record_to = arg("--record").map(PathBuf::from);
    let decision = match arg("--permission").as_deref() {
        Some("deny") => Decision::Deny,
        Some("cancel") => Decision::Cancel,
        _ => Decision::Approve,
    };
    let show_raw = std::env::args().any(|a| a == "--raw");
    let timeout = Duration::from_secs(arg("--timeout").and_then(|s| s.parse().ok()).unwrap_or(180));

    let (mut adapter, mut events) = AcpAdapter::spawn(opts)?;
    let started = match arg("--resume") {
        Some(r) => adapter.resume(&r).await,
        None => adapter.start().await,
    };
    if let Err(e) = started {
        while let Ok(ev) = events.try_recv() {
            if let Event::Raw { payload, .. } = ev
                && let Some(l) = payload["stderr"].as_str()
            {
                eprintln!("[stderr da CLI] {l}");
            }
        }
        return Err(e.into());
    }
    adapter.prompt(&prompt).await?;

    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    let mut failure = None;
    loop {
        tokio::select! {
            ev = events.recv() => {
                let Some(ev) = ev else { failure = Some("canal de eventos fechado".to_string()); break };
                if show_raw || !matches!(ev, Event::Raw { .. }) {
                    println!("{}", serde_json::to_string(&ev)?);
                }
                match &ev {
                    Event::PermissionRequested { id, .. } => adapter.respond_permission(id, decision).await?,
                    Event::TurnFinished { ok, error } => {
                        if !ok { failure = Some(format!("turno falhou: {error:?}")); }
                        break;
                    }
                    _ => {}
                }
            }
            _ = &mut deadline => { failure = Some(format!("timeout de {}s", timeout.as_secs())); break }
        }
    }
    adapter.close().await;
    match failure {
        Some(f) => Err(f.into()),
        None => Ok(()),
    }
}
