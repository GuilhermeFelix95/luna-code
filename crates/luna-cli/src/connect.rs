//! Conexao ao daemon, com inicio automatico (specs/api/protocol.md: "o daemon sobe sozinho no primeiro uso").

use luna_ipc::{client::Notification, Client, Endpoint};
use std::{io, time::Duration};
use tokio::{sync::mpsc, time::sleep};

/// Endpoint do daemon. `LUNA_ENDPOINT_SUFFIX` escolhe outra instancia (testes e perfis).
pub fn endpoint() -> io::Result<Endpoint> {
    match std::env::var("LUNA_ENDPOINT_SUFFIX") {
        Ok(s) if !s.is_empty() => Endpoint::with_suffix(&s),
        _ if cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1") => {
            Endpoint::with_suffix("dev")
        }
        _ => Endpoint::current_user(),
    }
}

/// Inicia `luna daemon` em segundo plano, sem janela e sem herdar a saida deste processo
/// (senao quem captura a saida de `luna run` ficaria bloqueado ate o daemon sair).
fn spawn_daemon() -> io::Result<()> {
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.arg("daemon");
    luna_ipc::process::spawn_detached(&mut cmd)
}

/// Conecta ao daemon. Com `autostart`, inicia o daemon se ninguem estiver ouvindo e espera ate 10 s.
pub async fn connect(autostart: bool) -> Result<(Client, mpsc::UnboundedReceiver<Notification>), String> {
    let endpoint = endpoint().map_err(|e| e.to_string())?;
    match Client::connect(&endpoint).await {
        Ok(c) => return Ok(c),
        Err(e) if !autostart => return Err(format!("o daemon nao esta rodando ({e}). Inicie com `luna daemon`")),
        Err(_) => {}
    }
    spawn_daemon().map_err(|e| format!("nao consegui iniciar o daemon: {e}"))?;
    let mut last = None;
    for _ in 0..100 {
        sleep(Duration::from_millis(100)).await;
        match Client::connect(&endpoint).await {
            Ok(c) => return Ok(c),
            Err(e) => last = Some(e),
        }
    }
    Err(format!("o daemon nao respondeu em 10 s ({})", last.map(|e| e.to_string()).unwrap_or_default()))
}
