//! Reproduz sessoes ACP reais gravadas (tests/fixtures/acp/) pelo tradutor, sem processo e sem rede.
//!
//! Para cada gravacao:
//! 1. cada linha recebida da CLI e entregue ao tradutor;
//! 2. cada resposta que o adaptador enviou a CLI e **regenerada** pelo tradutor e comparada com a
//!    gravada (se o tradutor mudar o que envia a CLI, o teste falha);
//! 3. os eventos do Luna resultantes sao comparados com `<nome>.events.jsonl` (referencia revisada
//!    por uma pessoa). Para regenerar a referencia depois de uma mudanca intencional:
//!    `UPDATE_GOLDEN=1 cargo test -p luna-adapters --test acp_replay` e revise o diff.

use luna_adapters::Translator;
use luna_protocol::{
    jsonrpc::{classify, id_key, Incoming},
    Decision, Event, State,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

fn dir() -> PathBuf {
    dir_of("opencode-1.19.6")
}

fn dir_of(fixture: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp").join(fixture)
}

fn decision_of(outcome: &Value, options: &[(String, String)]) -> Decision {
    if outcome["outcome"] == "cancelled" {
        return Decision::Cancel;
    }
    let option_id = outcome["optionId"].as_str().expect("optionId");
    let kind = &options.iter().find(|(id, _)| id == option_id).expect("opcao desconhecida na gravacao").1;
    match kind.as_str() {
        "allow_once" => Decision::Approve,
        "allow_always" => Decision::ApproveForSession,
        "reject_once" | "reject_always" => Decision::Deny,
        other => panic!("kind inesperado: {other}"),
    }
}

/// Reproduz a gravacao e devolve os eventos do Luna, na ordem em que o adaptador os emitiria.
fn replay(name: &str) -> Vec<Event> {
    replay_in(&dir(), "opencode", name)
}

fn replay_in(dir: &Path, cli: &str, name: &str) -> Vec<Event> {
    let text = fs::read_to_string(dir.join(format!("{name}.jsonl"))).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    let mut t = Translator::new(cli);
    let mut events = vec![];
    let mut prompt_id = None;
    let mut options_by_request: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut expected_errors: HashMap<String, (i64, &'static str)> = HashMap::new();

    for (n, line) in text.lines().enumerate() {
        let rec: Value = serde_json::from_str(line).unwrap();
        let msg = &rec["msg"];
        match rec["dir"].as_str().unwrap() {
            "out" => {
                if msg["method"] == "session/prompt" {
                    prompt_id = Some(id_key(&msg["id"]));
                    events.extend(t.begin_turn());
                } else if msg.get("result").is_some() && msg.get("method").is_none() {
                    // Resposta do adaptador a um pedido de permissao: o tradutor deve gerar exatamente isto.
                    let key = id_key(&msg["id"]);
                    let options = options_by_request.get(&key).unwrap_or_else(|| panic!("linha {}: resposta sem pedido", n + 1));
                    let reply = t.respond_permission(&key, decision_of(&msg["result"]["outcome"], options)).unwrap();
                    assert_eq!(reply.result, msg["result"], "linha {}: a resposta gerada difere da gravada", n + 1);
                    events.extend(reply.events);
                } else if let Some(err) = msg.get("error") {
                    // Resposta de erro a um pedido nao suportado.
                    let key = id_key(&msg["id"]);
                    let (code, message) = expected_errors.get(&key).unwrap_or_else(|| panic!("linha {}: erro sem pedido nao suportado", n + 1));
                    assert_eq!((err["code"].as_i64().unwrap(), err["message"].as_str().unwrap()), (*code, *message), "linha {}", n + 1);
                }
                // initialize, session/new etc.: tratados pela camada de E/S, nao pelo tradutor.
            }
            "in" => match classify(&msg.to_string()) {
                Incoming::Response { id, result } => {
                    if Some(id_key(&id)) == prompt_id {
                        events.extend(t.finish_turn(result.map_err(|e| e.to_string())));
                    }
                }
                Incoming::Notification { method, params } => events.extend(t.on_notification(&method, &params)),
                Incoming::Request { id, method, params } => {
                    if method == "session/request_permission" {
                        let options = params["options"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|o| (o["optionId"].as_str().unwrap().to_string(), o["kind"].as_str().unwrap().to_string()))
                            .collect();
                        options_by_request.insert(id_key(&id), options);
                    }
                    let outcome = t.on_request(&id, &method, &params);
                    events.extend(outcome.events);
                    if let Some(e) = outcome.error_reply {
                        expected_errors.insert(id_key(&id), e);
                    }
                }
                Incoming::Garbage(g) => panic!("linha {}: lixo na gravacao: {g}", n + 1),
            },
            other => panic!("dir inesperado: {other}"),
        }
    }
    events
}

fn as_lines(events: &[Event]) -> String {
    events.iter().map(|e| serde_json::to_string(e).unwrap() + "\n").collect()
}

/// Confere (ou regenera) a referencia `<nome>.events.jsonl`. Compara `Event` deserializado para
/// nao depender da ordem de chaves em `Value` (o `gpui` no workspace ativa `preserve_order` no `serde_json`).
fn check_golden(name: &str, events: &[Event]) {
    check_golden_in(&dir(), name, events)
}

fn check_golden_in(dir: &Path, name: &str, events: &[Event]) {
    let path = dir.join(format!("{name}.events.jsonl"));
    let atual = as_lines(events);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::write(&path, &atual).unwrap();
        return;
    }
    let esperado_str = fs::read_to_string(&path).unwrap_or_else(|_| panic!("falta {}; gere com UPDATE_GOLDEN=1", path.display()));
    let esperado: Vec<Event> = esperado_str
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("linha invalida no golden"))
        .collect();
    assert_eq!(events, esperado.as_slice(), "eventos de {name} mudaram (UPDATE_GOLDEN=1 para regenerar, depois revise)");
}

fn count(events: &[Event], f: impl Fn(&Event) -> bool) -> usize {
    events.iter().filter(|e| f(e)).count()
}

/// Invariantes que valem para qualquer turno bem formado.
fn assert_turno_bem_formado(events: &[Event]) {
    assert!(matches!(events.first(), Some(Event::Status { state: State::Working, .. })), "o turno comeca em working");
    let n = events.len();
    assert!(matches!(events[n - 2], Event::TurnFinished { .. }) && matches!(events[n - 1], Event::Status { state: State::Idle, .. }), "o turno termina em turn_finished + idle");
    assert_eq!(count(events, |e| matches!(e, Event::TurnFinished { .. })), 1, "exatamente um turn_finished");
    assert_eq!(count(events, |e| matches!(e, Event::PermissionRequested { .. })), count(events, |e| matches!(e, Event::PermissionResolved { .. })), "todo pedido de permissao e resolvido");
}

#[test]
fn streaming_sem_ferramentas() {
    let ev = replay("stream");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::MessageFinal { text, .. } if text == "OK")), "mensagem final OK: {ev:?}");
    assert!(ev.contains(&Event::TurnFinished { ok: true, error: None }));
    check_golden("stream", &ev);
}

#[test]
fn permissao_aprovada() {
    let ev = replay("permission-approve");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::PermissionRequested { tool, .. } if tool == "edit")));
    assert!(ev.iter().any(|e| matches!(e, Event::PermissionResolved { decision, .. } if decision == "approve")));
    assert!(ev.iter().any(|e| matches!(e, Event::ToolFinished { status, .. } if status == "completed")));
    assert!(ev.iter().any(|e| matches!(e, Event::MessageFinal { text, .. } if text == "Pronto.")));
    check_golden("permission-approve", &ev);
}

#[test]
fn permissao_negada() {
    let ev = replay("permission-deny");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::PermissionResolved { decision, .. } if decision == "deny")));
    assert!(ev.iter().any(|e| matches!(e, Event::ToolFinished { status, .. } if status == "failed")), "negar faz a ferramenta falhar");
    assert!(!ev.iter().any(|e| matches!(e, Event::ToolFinished { status, .. } if status == "completed")), "nada deve ter sido concluido");
    check_golden("permission-deny", &ev);
}

/// O pedido `fs/write_text_file` do OpenCode (capacidade que o Luna nao anuncia) recebe erro e nao trava.
#[test]
fn pedido_de_arquivo_nao_suportado_nao_derruba_a_sessao() {
    let ev = replay("permission-approve");
    assert!(
        ev.iter().any(|e| matches!(e, Event::Raw { payload, .. } if payload["unsupported_request"] == "fs/write_text_file")),
        "o pedido nao suportado deve aparecer como raw"
    );
    assert!(ev.contains(&Event::TurnFinished { ok: true, error: None }));
}

/// Sessao real do Antigravity 1.5.21 (`agy acp`): o mesmo adaptador ACP traduz a CLI nova.
#[test]
fn antigravity_streaming_sem_ferramentas() {
    let d = dir_of("antigravity-1.5.21");
    let ev = replay_in(&d, "antigravity", "stream");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::MessageFinal { text, .. } if text == "OK")), "mensagem final OK: {ev:?}");
    assert!(ev.contains(&Event::TurnFinished { ok: true, error: None }));
    check_golden_in(&d, "stream", &ev);
}

#[test]
fn antigravity_permissao_aprovada() {
    let d = dir_of("antigravity-1.5.21");
    let ev = replay_in(&d, "antigravity", "permission-approve");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::PermissionRequested { tool, .. } if tool == "run_command")));
    assert!(ev.iter().any(|e| matches!(e, Event::PermissionResolved { decision, .. } if decision == "approve")));
    assert!(ev.iter().any(|e| matches!(e, Event::ToolFinished { status, .. } if status == "completed")));
    assert!(ev.iter().any(|e| matches!(e, Event::MessageFinal { text, .. } if text.contains("ok-teste"))));
    check_golden_in(&d, "permission-approve", &ev);
}

#[test]
fn antigravity_permissao_negada() {
    let d = dir_of("antigravity-1.5.21");
    let ev = replay_in(&d, "antigravity", "permission-deny");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::PermissionResolved { decision, .. } if decision == "deny")));
    assert!(ev.iter().any(|e| matches!(e, Event::ToolFinished { status, .. } if status == "failed")), "negar faz a ferramenta falhar");
    assert!(!ev.iter().any(|e| matches!(e, Event::ToolFinished { status, .. } if status == "completed")), "nada deve ter sido concluido");
    check_golden_in(&d, "permission-deny", &ev);
}

#[test]
fn antigravity_retomada_com_contexto() {
    let d = dir_of("antigravity-1.5.21");
    let ev = replay_in(&d, "antigravity", "resume");
    assert_turno_bem_formado(&ev);
    assert!(ev.iter().any(|e| matches!(e, Event::MessageFinal { text, .. } if text.contains("OK"))));
    check_golden_in(&d, "resume", &ev);
}
