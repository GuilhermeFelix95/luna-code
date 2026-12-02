//! `luna run`: uma sessao de ponta a ponta, sem interface. Imprime os eventos como JSON, um por linha.

use crate::connect;
use luna_ipc::client::ServerMessage;
use luna_protocol::{Decision, Event};
use std::{path::PathBuf, process::ExitCode, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Approve,
    Deny,
    Ask,
}

struct Options {
    /// Sessao existente a continuar (em vez de criar uma).
    session: Option<String>,
    cli: Option<String>,
    cwd: PathBuf,
    prompt: String,
    policy: Policy,
    raw: bool,
    keep: bool,
    history: bool,
    timeout: Duration,
}

fn parse(args: Vec<String>) -> Result<Options, String> {
    let (mut session, mut cli, mut cwd, mut prompt) = (None, None, None, None);
    let (mut policy, mut raw, mut keep, mut history, mut timeout) = (Policy::Deny, false, false, false, 600u64);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} precisa de um valor"));
        match a.as_str() {
            "--session" => session = Some(value("--session")?),
            "--history" => history = true,
            "--cli" => cli = Some(value("--cli")?),
            "--cwd" => cwd = Some(PathBuf::from(value("--cwd")?)),
            "--timeout" => timeout = value("--timeout")?.parse().map_err(|_| "--timeout deve ser um numero de segundos".to_string())?,
            "--permission" => {
                policy = match value("--permission")?.as_str() {
                    "approve" => Policy::Approve,
                    "deny" => Policy::Deny,
                    "ask" => Policy::Ask,
                    o => return Err(format!("--permission invalido: {o} (approve, deny ou ask)")),
                }
            }
            "--raw" => raw = true,
            "--keep" => keep = true,
            p if !p.starts_with("--") => prompt = Some(p.to_string()),
            o => return Err(format!("opcao desconhecida: {o}")),
        }
    }
    let cwd = match cwd {
        Some(c) => c,
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    // O daemon exige caminho absoluto; o usuario pode passar um relativo.
    let cwd = std::path::absolute(&cwd).map_err(|e| format!("cwd invalido: {e}"))?;
    if session.is_none() && cli.is_none() {
        return Err("faltou --cli (ou --session para continuar uma sessao existente)".into());
    }
    Ok(Options {
        session,
        cli,
        cwd,
        prompt: prompt.ok_or("faltou o prompt")?,
        policy,
        raw,
        keep,
        history,
        timeout: Duration::from_secs(timeout),
    })
}

/// Decisao do CLI headless para um pedido de permissao. `AskUserQuestion` e sempre negado: o `luna run`
/// nao responde perguntas, e negar deixa o turno seguir. `None` = a politica `ask` pergunta no terminal.
fn decisao_sem_ui(policy: Policy, tool: &str) -> Option<Decision> {
    if tool == "AskUserQuestion" {
        return Some(Decision::Deny);
    }
    match policy {
        Policy::Approve => Some(Decision::Approve),
        Policy::Deny => Some(Decision::Deny),
        Policy::Ask => None,
    }
}

/// Pergunta ao usuario no terminal (`--permission ask`).
async fn ask(tool: &str, detail: &str) -> Decision {
    eprintln!("\n[permissao] {tool}: {detail}\n  [a]provar  [s]essao inteira  [n]egar  [c]ancelar o turno > ");
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    match lines.next_line().await {
        Ok(Some(l)) => match l.trim().to_lowercase().as_str() {
            "a" | "y" => Decision::Approve,
            "s" => Decision::ApproveForSession,
            "c" => Decision::Cancel,
            _ => Decision::Deny,
        },
        // Sem entrada (stdin fechado): nega, que e o lado seguro.
        _ => Decision::Deny,
    }
}

pub async fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let opts = parse(args)?;
    let (client, mut notifications) = connect::connect(true).await?;
    client.hello("luna-cli", env!("CARGO_PKG_VERSION")).await.map_err(|e| e.to_string())?;
    // Sessao nova (criada por este comando, fechada ao fim) ou existente (continua viva ao fim).
    let (session_id, from, created_here) = match &opts.session {
        Some(id) => {
            let sessions = client.session_list().await.map_err(|e| e.to_string())?;
            let info = sessions.iter().find(|s| &s.session_id == id).ok_or_else(|| format!("sessao desconhecida: {id}"))?;
            // Por padrao mostra so o que acontecer daqui para frente; `--history` mostra tudo.
            (id.clone(), if opts.history { 0 } else { info.last_seq }, false)
        }
        None => {
            let cli = opts.cli.as_deref().unwrap_or_default();
            let s = client.session_create(cli, &opts.cwd.display().to_string()).await.map_err(|e| format!("{e}\n{}", stderr_of(&e)))?;
            (s.session_id, 0, true)
        }
    };
    let session = SessionHandle { session_id };
    client.events_subscribe(&session.session_id, from).await.map_err(|e| e.to_string())?;
    client.session_prompt(&session.session_id, &opts.prompt).await.map_err(|e| e.to_string())?;

    let deadline = tokio::time::sleep(opts.timeout);
    tokio::pin!(deadline);
    let mut outcome: Result<bool, String> = Err("a conexao com o daemon terminou".into());
    loop {
        tokio::select! {
            n = notifications.recv() => {
                let Some(n) = n else { break };
                match n.parse() {
                    ServerMessage::Event(e) => {
                        if opts.raw || !matches!(e.event, Event::Raw { .. }) {
                            println!("{}", serde_json::to_string(&e.event).map_err(|e| e.to_string())?);
                        }
                        match &e.event {
                            Event::PermissionRequested { id, tool, detail, .. } => {
                                let decision = match decisao_sem_ui(opts.policy, tool) {
                                    Some(d) => d,
                                    None => ask(tool, detail).await,
                                };
                                client.permission_respond(&session.session_id, id, decision).await.map_err(|e| e.to_string())?;
                            }
                            Event::TurnFinished { ok, error } => {
                                outcome = if *ok { Ok(true) } else { Err(format!("o turno falhou: {}", error.clone().unwrap_or_default())) };
                                break;
                            }
                            _ => {}
                        }
                    }
                    ServerMessage::SessionClosed(_) => {
                        outcome = Err("a sessao foi encerrada pelo daemon".into());
                        break;
                    }
                    ServerMessage::EventsLagged(_) => {
                        outcome = Err("o cliente ficou para tras e perdeu eventos".into());
                        break;
                    }
                    ServerMessage::Unknown(_) => {}
                }
            }
            _ = &mut deadline => {
                outcome = Err(format!("timeout de {}s", opts.timeout.as_secs()));
                break;
            }
        }
    }
    if created_here && !opts.keep {
        let _ = client.session_close(&session.session_id).await;
    } else if created_here {
        eprintln!("sessao mantida: {}  (continue com `luna run --session {} \"...\"`)", session.session_id, session.session_id);
    }
    outcome.map(|_| ExitCode::SUCCESS)
}

struct SessionHandle {
    session_id: String,
}

/// Ultimas linhas do stderr da CLI, quando o daemon as enviou junto do erro.
fn stderr_of(e: &luna_ipc::client::CallError) -> String {
    match e {
        luna_ipc::client::CallError::Rpc(r) => r.data["stderr"].as_array().map(|a| a.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `AskUserQuestion` e sempre negado no `luna run`, qualquer que seja a politica (ver ipc-methods.md).
    #[test]
    fn ask_user_question_e_sempre_negado() {
        for policy in [Policy::Approve, Policy::Deny, Policy::Ask] {
            assert_eq!(decisao_sem_ui(policy, "AskUserQuestion"), Some(Decision::Deny));
        }
    }

    #[test]
    fn outras_ferramentas_seguem_a_politica() {
        assert_eq!(decisao_sem_ui(Policy::Approve, "Bash"), Some(Decision::Approve));
        assert_eq!(decisao_sem_ui(Policy::Deny, "Bash"), Some(Decision::Deny));
        assert_eq!(decisao_sem_ui(Policy::Ask, "Bash"), None, "a politica ask pergunta no terminal");
    }
}
