//! `luna run`: uma sessao de ponta a ponta, sem interface. Imprime os eventos como JSON, um por linha.

use crate::connect;
use luna_ipc::client::{Client, ServerMessage};
use luna_protocol::{api::QuestionRespondOutcome, Decision, Event};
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

/// O que o `luna run` responde, sem UI, a um evento que pede resposta.
#[derive(Debug, PartialEq)]
enum Resposta {
    /// Permissao decidida pela politica (`--permission approve|deny`).
    Permissao { id: String, decision: Decision },
    /// Pergunta (`question_requested`) recusada: sempre, em qualquer politica. O turno segue.
    PerguntaRecusada { id: String },
    /// Permissao da politica `ask`: pergunta no terminal.
    PermissaoAoUsuario { id: String, tool: String, detail: String },
}

/// Funcao pura: evento -> resposta do `luna run`. `None` = o evento nao pede resposta.
fn resposta_para(policy: Policy, evento: &Event) -> Option<Resposta> {
    match evento {
        Event::QuestionRequested { id, .. } => Some(Resposta::PerguntaRecusada { id: id.clone() }),
        Event::PermissionRequested { id, tool, detail, .. } => Some(match policy {
            Policy::Approve => Resposta::Permissao { id: id.clone(), decision: Decision::Approve },
            Policy::Deny => Resposta::Permissao { id: id.clone(), decision: Decision::Deny },
            Policy::Ask => Resposta::PermissaoAoUsuario { id: id.clone(), tool: tool.clone(), detail: detail.clone() },
        }),
        _ => None,
    }
}

/// Falha de resposta vira aviso em stderr. `None` = resposta aceita. Não aborta o turno.
fn aviso_de_resposta(r: Result<(), String>) -> Option<String> {
    r.err().map(|e| format!("aviso: resposta nao aceita pelo daemon ({e}); o turno segue"))
}

/// Envia a resposta ao daemon. Só a politica `ask` espera o usuario no terminal.
async fn responder(client: &Client, session_id: &str, resposta: Resposta) -> Result<(), String> {
    let r = match resposta {
        Resposta::Permissao { id, decision } => client.permission_respond(session_id, &id, decision).await,
        Resposta::PerguntaRecusada { id } => client.question_respond(session_id, &id, QuestionRespondOutcome::Dismissed, vec![]).await,
        Resposta::PermissaoAoUsuario { id, tool, detail } => {
            let decision = ask(&tool, &detail).await;
            client.permission_respond(session_id, &id, decision).await
        }
    };
    r.map_err(|e| e.to_string())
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
                        // `commands_available` e so para a GUI (menu «/»): o `run` nao o imprime.
                        let oculto = match &e.event {
                            Event::Raw { .. } => !opts.raw,
                            Event::CommandsAvailable { .. } => true,
                            _ => false,
                        };
                        if !oculto {
                            println!("{}", serde_json::to_string(&e.event).map_err(|e| e.to_string())?);
                        }
                        if let Some(resposta) = resposta_para(opts.policy, &e.event)
                            && let Some(aviso) = aviso_de_resposta(responder(&client, &session.session_id, resposta).await)
                        {
                            eprintln!("{aviso}");
                        }
                        if let Event::TurnFinished { ok, error } = &e.event {
                            outcome = if *ok { Ok(true) } else { Err(format!("o turno falhou: {}", error.clone().unwrap_or_default())) };
                            break;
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
                    ServerMessage::ComputerControl(_) | ServerMessage::PluginOutput(_) | ServerMessage::Unknown(_) => {}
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
    use luna_protocol::QuestionOutcome;

    fn pergunta() -> Event {
        Event::QuestionRequested { id: "q1".into(), questions: vec![] }
    }

    fn permissao(tool: &str) -> Event {
        Event::PermissionRequested { id: "0".into(), tool: tool.into(), detail: "ls".into(), options: vec![] }
    }

    /// `question_requested` e sempre recusado no `luna run`, em qualquer politica (ipc-methods.md, `question.respond`).
    #[test]
    fn pergunta_e_sempre_recusada() {
        for policy in [Policy::Approve, Policy::Deny, Policy::Ask] {
            assert_eq!(resposta_para(policy, &pergunta()), Some(Resposta::PerguntaRecusada { id: "q1".into() }));
        }
    }

    #[test]
    fn permissao_segue_a_politica() {
        assert_eq!(resposta_para(Policy::Approve, &permissao("Bash")), Some(Resposta::Permissao { id: "0".into(), decision: Decision::Approve }));
        assert_eq!(resposta_para(Policy::Deny, &permissao("Bash")), Some(Resposta::Permissao { id: "0".into(), decision: Decision::Deny }));
        assert_eq!(
            resposta_para(Policy::Ask, &permissao("Bash")),
            Some(Resposta::PermissaoAoUsuario { id: "0".into(), tool: "Bash".into(), detail: "ls".into() }),
            "a politica ask pergunta no terminal"
        );
    }

    /// Falha ao responder (ex.: `-32004` numa corrida) vira aviso e o `luna run` segue o turno.
    #[test]
    fn falha_ao_responder_vira_aviso_e_nao_aborta() {
        assert_eq!(aviso_de_resposta(Ok(())), None);
        let aviso = aviso_de_resposta(Err("erro -32004: pergunta ja respondida".into())).expect("deve avisar");
        assert!(aviso.contains("-32004"), "{aviso}");
        assert!(aviso.contains("o turno segue"), "{aviso}");
    }

    /// Eventos que nao pedem resposta nao geram nada.
    #[test]
    fn evento_sem_pedido_nao_gera_resposta() {
        assert_eq!(resposta_para(Policy::Approve, &Event::TurnFinished { ok: true, error: None }), None);
        assert_eq!(resposta_para(Policy::Deny, &Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Answered }), None);
    }
}
