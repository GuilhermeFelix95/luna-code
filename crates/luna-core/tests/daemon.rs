//! O daemon inteiro, de ponta a ponta, pela conexao real (named pipe ou socket Unix), com adaptadores
//! roteirizados. Cobre o contrato de specs/api/ipc-methods.md.

mod common;

use common::*;
use luna_core::CoreConfig;
use luna_ipc::{
    client::{CallError, Client, ServerMessage},
    framing::{self, MAX_LINE_BYTES},
};
use luna_protocol::{api::error_code, Decision, Event, State, PROTOCOL_VERSION};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{
    io::{AsyncWriteExt, BufReader},
    time::timeout,
};

fn code(e: CallError) -> i64 {
    e.code().unwrap_or_else(|| panic!("esperava erro do daemon, veio {e:?}"))
}

// ---------- handshake, metodos e erros ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hello_confere_a_versao_do_contrato() {
    let d = start_daemon().await;
    let (client, _n) = Client::connect(&d.endpoint).await.unwrap();
    let h = client.hello("teste", "0.0.1").await.unwrap();
    assert_eq!(h.protocol_version, PROTOCOL_VERSION);
    assert_eq!(h.sessions, 0);
    assert_eq!(h.pid, std::process::id(), "o daemon do teste roda neste processo");
    let err = client.call_raw("daemon.hello", json!({ "client_name": "x", "client_version": "1", "protocol_version": 99 })).await.unwrap_err();
    assert_eq!(code(err), error_code::PROTOCOL_MISMATCH);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn erros_de_metodo_parametros_cli_e_pasta() {
    let d = start_daemon().await;
    let (c, _n) = connect(&d).await;
    assert_eq!(code(c.call_raw("nao.existe", json!({})).await.unwrap_err()), error_code::METHOD_NOT_FOUND);
    assert_eq!(code(c.call_raw("session.create", json!({ "cli": "scripted" })).await.unwrap_err()), error_code::INVALID_PARAMS, "falta cwd");
    assert_eq!(code(c.call_raw("session.create", json!({ "cli": 7, "cwd": "/x" })).await.unwrap_err()), error_code::INVALID_PARAMS, "tipo errado");
    assert_eq!(code(c.session_create("scripted", "relativo/pasta").await.unwrap_err()), error_code::INVALID_PARAMS, "cwd relativo");
    let inexistente = std::env::temp_dir().join("luna-pasta-que-nao-existe-xyz").display().to_string();
    assert_eq!(code(c.session_create("scripted", &inexistente).await.unwrap_err()), error_code::INVALID_PARAMS, "cwd inexistente");
    assert_eq!(code(c.session_create("cli-desconhecida", &cwd()).await.unwrap_err()), error_code::CLI_UNSUPPORTED);
    let err = c.session_create("boom", &cwd()).await.unwrap_err();
    assert_eq!(err.code(), Some(error_code::ADAPTER_FAILED));
    assert!(matches!(&err, CallError::Rpc(e) if e.data.get("stderr").is_some()), "data.stderr presente: {err:?}");
    assert_eq!(c.session_list().await.unwrap().len(), 0, "falhas nao deixam sessao para tras");
    assert_eq!(code(c.session_prompt("s999", "oi").await.unwrap_err()), error_code::SESSION_NOT_FOUND);
    assert_eq!(code(c.session_close("s999").await.unwrap_err()), error_code::SESSION_NOT_FOUND);
    assert_eq!(code(c.events_subscribe("s999", 0).await.unwrap_err()), error_code::SESSION_NOT_FOUND);
}

/// CLI cujo programa nao existe: erro tipado `cli_not_installed` (-32008), nao o generico -32003.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cli_nao_instalada_tem_erro_tipado() {
    let d = start_daemon().await;
    let (c, _n) = connect(&d).await;
    let err = c.session_create("ausente", &cwd()).await.unwrap_err();
    assert_eq!(err.code(), Some(error_code::CLI_NOT_INSTALLED), "{err:?}");
    assert!(
        matches!(&err, CallError::Rpc(e) if e.data["cli"] == "ausente" && e.data["program"] == "agy-que-nao-existe"),
        "data: {{ cli, program }}: {err:?}"
    );
    assert_eq!(code(c.session_resume("ausente", &cwd(), "ref").await.unwrap_err()), error_code::CLI_NOT_INSTALLED, "tambem ao retomar");
    assert_eq!(c.session_list().await.unwrap().len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prompt_vazio_e_recusado() {
    let d = start_daemon().await;
    let (c, _n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    assert_eq!(code(c.session_prompt(&s.session_id, "   ").await.unwrap_err()), error_code::INVALID_PARAMS);
}

// ---------- fluxo completo ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fluxo_completo_com_permissao_aprovada() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    assert_eq!((s.session_id.as_str(), s.session_ref.as_str(), s.cli.as_str()), ("s1", "ses_test", "scripted"));

    let sub = c.events_subscribe(&s.session_id, 0).await.unwrap();
    assert_eq!((sub.first_seq, sub.truncated), (1, false));
    c.session_prompt(&s.session_id, "crie a.txt").await.unwrap();

    // Ate o pedido de permissao.
    let ate_pedido = events_until(&mut n, is_permission_request).await;
    assert_contiguous(&ate_pedido, 1);
    assert!(matches!(ate_pedido[0].event, Event::SessionStarted { .. }), "o seq 1 e sempre session_started");

    // Enquanto espera a decisao, a lista mostra o estado e o pedido pendente.
    let info = c.session_list().await.unwrap().remove(0);
    assert!(info.turn_active);
    assert_eq!(info.pending_permission.as_ref().map(|p| (p.id.as_str(), p.tool.as_str())), Some(("0", "edit")));
    // Um segundo prompt no meio do turno e recusado.
    assert_eq!(code(c.session_prompt(&s.session_id, "outro").await.unwrap_err()), error_code::TURN_IN_PROGRESS);

    c.permission_respond(&s.session_id, "0", Decision::Approve).await.unwrap();
    let resto = events_until(&mut n, is_turn_finished).await;
    assert_contiguous(&resto, ate_pedido.last().unwrap().seq.unwrap() + 1);
    assert!(resto.iter().any(|e| matches!(&e.event, Event::PermissionResolved { decision, .. } if decision == "approve")));
    assert!(resto.iter().any(|e| matches!(&e.event, Event::ToolFinished { status, .. } if status == "completed")));
    assert!(resto.last().map(|e| matches!(e.event, Event::TurnFinished { ok: true, .. })).unwrap());

    // O estado volta ao repouso e um novo turno e aceito.
    let ate_idle = events_until(&mut n, |e| matches!(e, Event::Status { state: State::Idle, .. })).await;
    let info = c.session_list().await.unwrap().remove(0);
    assert_eq!((info.status, info.turn_active, info.pending_permission.is_none()), (Some(State::Idle), false, true));
    assert_eq!(info.last_seq, ate_idle.last().unwrap().seq.unwrap());
    c.session_prompt(&s.session_id, "de novo").await.unwrap();
    let seg = events_until(&mut n, is_turn_finished).await;
    assert!(seg.iter().any(|e| matches!(&e.event, Event::MessageFinal { text, .. } if text == "segundo")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permissao_negada_e_cancelada() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    for (decisao, esperado_ok) in [(Decision::Deny, true), (Decision::Cancel, false)] {
        let s = c.session_create("scripted", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        c.session_prompt(&s.session_id, "x").await.unwrap();
        events_until(&mut n, is_permission_request).await;
        c.permission_respond(&s.session_id, "0", decisao).await.unwrap();
        let ev = events_until(&mut n, is_turn_finished).await;
        assert!(ev.iter().any(|e| matches!(&e.event, Event::ToolFinished { status, .. } if status == "failed")), "{decisao:?}");
        assert!(matches!(ev.last().unwrap().event, Event::TurnFinished { ok, .. } if ok == esperado_ok), "{decisao:?}: {:?}", ev.last());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn erros_de_permissao() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    assert_eq!(code(c.permission_respond(&s.session_id, "0", Decision::Approve).await.unwrap_err()), error_code::PERMISSION_NOT_FOUND, "nada pendente");
    c.session_prompt(&s.session_id, "x").await.unwrap();
    events_until(&mut n, is_permission_request).await;
    assert_eq!(code(c.permission_respond(&s.session_id, "id-errado", Decision::Approve).await.unwrap_err()), error_code::PERMISSION_NOT_FOUND);
    c.permission_respond(&s.session_id, "0", Decision::Approve).await.unwrap();
    assert_eq!(code(c.permission_respond(&s.session_id, "0", Decision::Approve).await.unwrap_err()), error_code::PERMISSION_NOT_FOUND, "responder duas vezes");
    assert_eq!(code(c.call_raw("permission.respond", json!({ "session_id": "s1", "id": "0", "decision": "talvez" })).await.unwrap_err()), error_code::INVALID_PARAMS);
}

// ---------- reanexar: a UI fecha e a sessao continua ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fechar_o_cliente_nao_encerra_a_sessao_e_outro_cliente_reanexa() {
    let d = start_daemon().await;
    let sid;
    let vistos_pelo_primeiro;
    {
        let (a, mut na) = connect(&d).await;
        let s = a.session_create("scripted", &cwd()).await.unwrap();
        sid = s.session_id;
        a.events_subscribe(&sid, 0).await.unwrap();
        a.session_prompt(&sid, "x").await.unwrap();
        // Espera o `status: waiting_permission`, que o adaptador emite logo depois do pedido e antes de bloquear na
        // decisao. Parar no pedido deixava o log ainda mudando: `session.list` e `events.subscribe` podiam ler antes
        // ou depois desse evento, e o historico do reanexar nao batia com o `last_seq` lido.
        vistos_pelo_primeiro = events_until(&mut na, |e| matches!(e, Event::Status { state: State::WaitingPermission, .. })).await;
        // O cliente A sai com o turno parado na permissao.
    }
    let (b, mut nb) = connect(&d).await;
    let lista = b.session_list().await.unwrap();
    assert_eq!(lista.len(), 1, "a sessao sobreviveu");
    assert_eq!(lista[0].pending_permission.as_ref().map(|p| p.id.as_str()), Some("0"), "o pedido continua pendente");

    // O cliente B recebe o historico exatamente como o A viu, alem do delta acumulado da mensagem em andamento...
    let sub = b.events_subscribe(&sid, 0).await.unwrap();
    assert_eq!(sub.replaying, lista[0].last_seq, "o historico inteiro e reenviado");
    let historico = events_until(&mut nb, |e| matches!(e, Event::Status { state: State::WaitingPermission, .. })).await;
    let historico_pers: Vec<_> = historico.iter().filter(|e| e.seq.is_some()).collect();
    let vistos_pers: Vec<_> = vistos_pelo_primeiro.iter().filter(|e| e.seq.is_some()).collect();
    assert_eq!(historico_pers.len() as u64, sub.replaying);
    assert_eq!(
        historico_pers[..vistos_pers.len()].iter().map(|e| (e.seq, e.event.clone())).collect::<Vec<_>>(),
        vistos_pers.iter().map(|e| (e.seq, e.event.clone())).collect::<Vec<_>>()
    );
    // O delta acumulado da mensagem em andamento vem depois do replay, com seq: None.
    let delta_acum = timeout(Duration::from_secs(5), nb.recv()).await.unwrap().unwrap().parse();
    assert!(matches!(
        delta_acum,
        ServerMessage::Event(ref e) if e.seq.is_none() && matches!(&e.event, Event::MessageDelta { text, .. } if text == "Vou escrever.")
    ), "esperava delta acumulado sem seq, veio {delta_acum:?}");

    // ...e pode decidir e acompanhar o resto ao vivo, sem lacuna.
    b.permission_respond(&sid, "0", Decision::Approve).await.unwrap();
    let resto = events_until(&mut nb, is_turn_finished).await;
    assert_contiguous(&resto, historico.last().unwrap().seq.unwrap() + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reanexar_com_from_recebe_so_o_que_faltou() {
    let d = start_daemon().await;
    let (a, mut na) = connect(&d).await;
    let s = a.session_create("scripted", &cwd()).await.unwrap();
    a.events_subscribe(&s.session_id, 0).await.unwrap();
    a.session_prompt(&s.session_id, "x").await.unwrap();
    events_until(&mut na, |e| matches!(e, Event::Status { state: State::WaitingPermission, .. })).await;
    let corte = 2;

    let (b, mut nb) = connect(&d).await;
    let sub = b.events_subscribe(&s.session_id, corte).await.unwrap();
    assert_eq!(sub.replaying, sub.last_seq - corte, "so o que veio depois do corte");
    let parcial = events_until(&mut nb, |e| matches!(e, Event::Status { state: State::WaitingPermission, .. })).await;
    assert_eq!(parcial.iter().filter(|e| e.seq.is_some()).count() as u64, sub.replaying);
    assert_contiguous(&parcial, corte + 1);
    // from alem do fim: nada reenviado e sem erro.
    let sub = b.events_unsubscribe(&s.session_id).await.and(b.events_subscribe(&s.session_id, 9999).await).unwrap();
    assert_eq!((sub.replaying, sub.truncated), (0, false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn historico_alem_do_limite_marca_truncado() {
    let d = start_daemon_with(CoreConfig { max_log_events: 4, broadcast_capacity: 4096, ..CoreConfig::default() }).await;
    let (c, mut n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    c.session_prompt(&s.session_id, "x").await.unwrap();
    events_until(&mut n, is_permission_request).await;
    c.permission_respond(&s.session_id, "0", Decision::Approve).await.unwrap();
    events_until(&mut n, |e| matches!(e, Event::Status { state: State::Idle, .. })).await;
    let (b, _nb) = connect(&d).await;
    let sub = b.events_subscribe(&s.session_id, 0).await.unwrap();
    assert!(sub.truncated, "o inicio ja foi descartado");
    assert_eq!(sub.replaying, 4);
    assert_eq!(sub.last_seq - sub.first_seq + 1, 4);
    assert!(sub.first_seq > 1);
}

// ---------- assinaturas ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn assinatura_duplicada_e_recusada_e_pode_reassinar_depois_de_cancelar() {
    let d = start_daemon().await;
    let (c, _n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    assert_eq!(code(c.events_subscribe(&s.session_id, 0).await.unwrap_err()), error_code::ALREADY_SUBSCRIBED);
    c.events_unsubscribe(&s.session_id).await.unwrap();
    c.events_unsubscribe(&s.session_id).await.unwrap(); // idempotente
    c.events_subscribe(&s.session_id, 0).await.unwrap();
}

/// A resposta do `subscribe` chega ANTES de qualquer notificacao `event`, como no exemplo da spec.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resposta_do_subscribe_vem_antes_dos_eventos() {
    let d = start_daemon().await;
    let (c, _n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    drop(c);

    let conn = luna_ipc::connect(&d.endpoint).await.unwrap();
    let (rd, mut wr) = tokio::io::split(conn);
    let mut rd = BufReader::new(rd);
    framing::write_message(&mut wr, &json!({ "jsonrpc": "2.0", "id": 1, "method": "events.subscribe", "params": { "session_id": s.session_id } })).await.unwrap();
    let primeira: Value = serde_json::from_str(&framing::read_line(&mut rd, MAX_LINE_BYTES).await.unwrap().unwrap()).unwrap();
    assert_eq!(primeira["id"], 1, "a primeira linha tem de ser a resposta: {primeira}");
    assert_eq!(primeira["result"]["replaying"], 1);
    let segunda: Value = serde_json::from_str(&framing::read_line(&mut rd, MAX_LINE_BYTES).await.unwrap().unwrap()).unwrap();
    assert_eq!(segunda["method"], "event");
    assert_eq!(segunda["params"]["event"]["type"], "session_started");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fechar_a_sessao_avisa_os_assinantes_e_a_remove() {
    let d = start_daemon().await;
    let (a, mut na) = connect(&d).await;
    let (b, mut nb) = connect(&d).await;
    let s = a.session_create("scripted", &cwd()).await.unwrap();
    a.events_subscribe(&s.session_id, 0).await.unwrap();
    b.events_subscribe(&s.session_id, 0).await.unwrap();
    a.session_close(&s.session_id).await.unwrap();
    for n in [&mut na, &mut nb] {
        loop {
            let m = timeout(Duration::from_secs(10), n.recv()).await.expect("session.closed nao chegou").unwrap().parse();
            if matches!(m, ServerMessage::SessionClosed(ref c) if c.session_id == s.session_id) {
                break;
            }
        }
    }
    assert!(a.session_list().await.unwrap().is_empty());
    assert_eq!(code(a.session_prompt(&s.session_id, "x").await.unwrap_err()), error_code::SESSION_NOT_FOUND);
}

/// Um cliente lento perde eventos, recebe `events.lagged` e se recupera reassinando com `from`: sem lacunas.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cliente_lento_recebe_lagged_e_se_recupera() {
    let d = start_daemon_with(CoreConfig { max_log_events: 50_000, broadcast_capacity: 8, ..CoreConfig::default() }).await;
    let (c, mut n) = connect(&d).await;
    let s = c.session_create("flood", &cwd()).await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    c.session_prompt(&s.session_id, "inunda").await.unwrap();
    // Nao le nada por um tempo: o buffer da conexao enche e o canal ao vivo estoura.
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let mut recebidos: Vec<u64> = vec![];
    let last = loop {
        let m = timeout(Duration::from_secs(30), n.recv()).await.expect("travou").expect("conexao fechou").parse();
        match m {
            ServerMessage::Event(e) => {
                if let Some(seq) = e.seq {
                    recebidos.push(seq);
                }
            }
            ServerMessage::EventsLagged(l) => break l.last_seq,
            other => panic!("inesperado: {other:?}"),
        }
    };
    assert_eq!(recebidos.last().copied(), Some(last), "last_seq do lagged = ultimo seq entregue");
    assert_contiguous_u64(&recebidos);

    // Recupera: reassina a partir do ultimo seq recebido e le ate o fim do turno. O flood pode ainda estar
    // em andamento quando a nova assinatura comeca; nesse caso o canal ao vivo estoura de novo e o daemon
    // manda outro `events.lagged`. O protocolo manda reassinar a partir do ultimo seq entregue, entao repete.
    let mut resto: Vec<u64> = vec![];
    let mut de = last;
    let mut assinaturas = 0;
    'recuperacao: loop {
        // Teto: cada `events.lagged` na recuperacao gera uma nova assinatura. Passar de 20 significa que o cliente
        // nunca alcanca o fluxo, e o teste falha em vez de travar.
        assinaturas += 1;
        assert!(assinaturas <= 20, "mais de 20 assinaturas na recuperacao (ultimo seq entregue: {de})");
        c.events_subscribe(&s.session_id, de).await.unwrap();
        loop {
            let m = timeout(Duration::from_secs(60), n.recv()).await.expect("travou na recuperacao").unwrap().parse();
            match m {
                ServerMessage::Event(e) => {
                    let fim = matches!(e.event, Event::TurnFinished { .. });
                    if let Some(seq) = e.seq {
                        resto.push(seq);
                    }
                    if fim {
                        break 'recuperacao;
                    }
                }
                ServerMessage::EventsLagged(l) => {
                    assert_eq!(l.last_seq, resto.last().copied().unwrap_or(de), "last_seq do lagged na recuperacao");
                    de = l.last_seq;
                    break;
                }
                other => panic!("inesperado na recuperacao: {other:?}"),
            }
        }
    }
    assert_eq!(resto[0], last + 1, "retoma exatamente onde parou");
    assert_contiguous_u64(&resto);
}

fn assert_contiguous_u64(seqs: &[u64]) {
    for w in seqs.windows(2) {
        assert_eq!(w[1], w[0] + 1, "lacuna entre {} e {}", w[0], w[1]);
    }
}

// ---------- varias sessoes e concorrencia ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sessoes_sao_isoladas_e_resume_e_idempotente() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    let a = c.session_create("scripted", &cwd()).await.unwrap();
    let b = c.session_create("scripted", &cwd()).await.unwrap();
    assert_ne!(a.session_id, b.session_id);
    c.events_subscribe(&a.session_id, 0).await.unwrap();
    c.session_prompt(&a.session_id, "x").await.unwrap();
    events_until(&mut n, is_permission_request).await;
    let lista = c.session_list().await.unwrap();
    let (la, lb) = (lista.iter().find(|i| i.session_id == a.session_id).unwrap(), lista.iter().find(|i| i.session_id == b.session_id).unwrap());
    assert!(la.turn_active && !lb.turn_active, "o turno de uma nao afeta a outra");
    assert_eq!(lb.last_seq, 1, "a outra sessao so tem o session_started");

    // resume da mesma CLI e referencia devolve a existente, sem criar outra
    let r = c.session_resume("scripted", &cwd(), "ses_test").await.unwrap();
    assert!(r.session_id == a.session_id || r.session_id == b.session_id);
    assert_eq!(c.session_list().await.unwrap().len(), 2);
    // referencia que o adaptador nao conhece: falha de adaptador
    assert_eq!(code(c.session_resume("scripted", &cwd(), "ref-desconhecida").await.unwrap_err()), error_code::ADAPTER_FAILED);
    assert_eq!(c.session_list().await.unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dois_clientes_disputando_o_mesmo_turno_so_um_vence() {
    let d = start_daemon().await;
    let (a, _na) = connect(&d).await;
    let (b, _nb) = connect(&d).await;
    let s = a.session_create("scripted", &cwd()).await.unwrap();
    let (ra, rb) = tokio::join!(a.session_prompt(&s.session_id, "a"), b.session_prompt(&s.session_id, "b"));
    let vencedores = [ra.is_ok(), rb.is_ok()].iter().filter(|x| **x).count();
    assert_eq!(vencedores, 1, "exatamente um prompt aceito: {ra:?} / {rb:?}");
    let perdedor = if ra.is_err() { ra } else { rb };
    assert_eq!(code(perdedor.unwrap_err()), error_code::TURN_IN_PROGRESS);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn varias_sessoes_simultaneas_tem_seq_independentes() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    let mut ids = vec![];
    for _ in 0..12 {
        let s = c.session_create("scripted", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        ids.push(s.session_id);
    }
    for id in &ids {
        c.session_prompt(id, "x").await.unwrap();
    }
    // Cada sessao pede permissao uma vez; responde a todas.
    let mut pedidos = std::collections::HashSet::new();
    while pedidos.len() < ids.len() {
        let m = timeout(Duration::from_secs(20), n.recv()).await.expect("pedido nao chegou").unwrap().parse();
        if let ServerMessage::Event(e) = m
            && is_permission_request(&e.event)
        {
            pedidos.insert(e.session_id);
        }
    }
    for id in &ids {
        c.permission_respond(id, "0", Decision::Approve).await.unwrap();
    }
    let mut por_sessao: std::collections::HashMap<String, Vec<u64>> = Default::default();
    let mut fim = std::collections::HashSet::new();
    while fim.len() < ids.len() {
        let m = timeout(Duration::from_secs(20), n.recv()).await.expect("fim de turno nao chegou").unwrap().parse();
        if let ServerMessage::Event(e) = m {
            if is_turn_finished(&e.event) {
                fim.insert(e.session_id.clone());
            }
            if let Some(seq) = e.seq {
                por_sessao.entry(e.session_id).or_default().push(seq);
            }
        }
    }
    // Depois do `permission_requested` (ja consumido na 1a fase) os seq continuam sem lacuna em cada sessao.
    for (sid, seqs) in por_sessao {
        assert_contiguous_u64(&seqs);
        assert!(seqs.len() > 1, "{sid}");
    }
}

// ---------- abuso: lixo, linha gigante, encerramento ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn json_invalido_gera_parse_error_e_a_conexao_continua_util() {
    let d = start_daemon().await;
    let conn = luna_ipc::connect(&d.endpoint).await.unwrap();
    let (rd, mut wr) = tokio::io::split(conn);
    let mut rd = BufReader::new(rd);
    wr.write_all(b"isto nao e json\n").await.unwrap();
    wr.write_all(b"{\"foo\":\"bar\"}\n").await.unwrap();
    wr.write_all(b"\n").await.unwrap(); // linha vazia e ignorada
    framing::write_message(&mut wr, &json!({ "jsonrpc": "2.0", "id": 7, "method": "daemon.hello", "params": { "client_name": "x", "client_version": "1", "protocol_version": PROTOCOL_VERSION } })).await.unwrap();

    let mut respostas: Vec<Value> = vec![];
    for _ in 0..3 {
        respostas.push(serde_json::from_str(&framing::read_line(&mut rd, MAX_LINE_BYTES).await.unwrap().unwrap()).unwrap());
    }
    assert_eq!(respostas[0]["error"]["code"], error_code::PARSE_ERROR);
    assert_eq!(respostas[0]["id"], Value::Null);
    assert_eq!(respostas[1]["error"]["code"], error_code::INVALID_REQUEST);
    assert_eq!(respostas[2]["id"], 7, "depois do lixo a conexao ainda atende pedidos validos");
    assert!(respostas[2]["result"]["pid"].is_number());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn linha_maior_que_o_limite_e_recusada_e_a_conexao_fecha() {
    let d = start_daemon().await;
    let conn = luna_ipc::connect(&d.endpoint).await.unwrap();
    let (rd, mut wr) = tokio::io::split(conn);
    let mut rd = BufReader::new(rd);
    // Escreve numa tarefa: o servidor recusa antes de ler tudo, e a escrita pode falhar no fim (esperado).
    let escritor = tokio::spawn(async move {
        let bloco = vec![b'a'; 1024 * 1024];
        for _ in 0..(MAX_LINE_BYTES / bloco.len() + 2) {
            if wr.write_all(&bloco).await.is_err() {
                return;
            }
        }
        let _ = wr.write_all(b"\n").await;
    });
    let resposta = timeout(Duration::from_secs(30), framing::read_line(&mut rd, MAX_LINE_BYTES)).await.expect("travou").unwrap().expect("deveria responder antes de fechar");
    let v: Value = serde_json::from_str(&resposta).unwrap();
    assert_eq!(v["error"]["code"], error_code::INVALID_REQUEST, "{v}");
    // E depois fecha a conexao.
    assert!(timeout(Duration::from_secs(30), framing::read_line(&mut rd, MAX_LINE_BYTES)).await.expect("travou").map(|l| l.is_none()).unwrap_or(true));
    escritor.abort();
    // O daemon segue vivo para outros clientes.
    let (c, _n) = connect(&d).await;
    assert!(c.session_list().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_fecha_as_sessoes_avisa_e_libera_o_endpoint() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    c.shutdown().await.unwrap();

    timeout(Duration::from_secs(20), d.task).await.expect("o servidor nao encerrou").unwrap().unwrap();
    let mut avisado = false;
    while let Ok(Some(m)) = timeout(Duration::from_secs(5), n.recv()).await {
        if matches!(m.parse(), ServerMessage::SessionClosed(_)) {
            avisado = true;
            break;
        }
    }
    assert!(avisado, "os assinantes recebem session.closed no shutdown");
    // O endpoint ficou livre: um novo daemon pode subir. No Windows o named pipe so some quando
    // o cliente solta a instancia conectada; por isso soltamos `c`/`n` e tentamos por ate 5 s.
    drop(c);
    drop(n);
    let inicio = std::time::Instant::now();
    let _novo = loop {
        match luna_ipc::Listener::bind(&d.endpoint) {
            Ok(l) => break l,
            Err(e) if inicio.elapsed() < Duration::from_secs(5) => {
                let _ = e;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => panic!("o endpoint deveria estar livre: {e}"),
        }
    };
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notificacoes_multi_cliente_workspace_e_sessao() {
    let d = start_daemon().await;
    let (a, _na) = connect(&d).await;
    let (b, mut nb) = connect(&d).await;
    b.state_subscribe().await.unwrap();

    let ws = a.workspace_open(&cwd()).await.unwrap();
    let s = a.session_create("scripted", &cwd()).await.unwrap();
    a.session_rename(&s.session_id, "Nova aba").await.unwrap();
    a.session_close(&s.session_id).await.unwrap();
    a.workspace_close(&ws.workspace_id).await.unwrap();
    drop(b);

    let mut saw_ws_open = false;
    let mut saw_sess_create = false;
    let mut saw_sess_update = false;
    let mut saw_sess_close = false;
    let mut saw_ws_close = false;
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), nb.recv()).await {
        match msg.method.as_str() {
            "workspace.changed" => match msg.params["kind"].as_str() {
                Some("opened") if msg.params["workspace_id"] == ws.workspace_id => saw_ws_open = true,
                Some("closed") if msg.params["workspace_id"] == ws.workspace_id => saw_ws_close = true,
                _ => {}
            },
            "session.changed" => match msg.params["kind"].as_str() {
                Some("created") if msg.params["session_id"] == s.session_id => saw_sess_create = true,
                Some("updated") if msg.params["session_id"] == s.session_id => saw_sess_update = true,
                Some("closed") if msg.params["session_id"] == s.session_id => saw_sess_close = true,
                _ => {}
            },
            _ => {}
        }
        if saw_ws_open && saw_sess_create && saw_sess_update && saw_sess_close && saw_ws_close {
            break;
        }
    }
    assert!(saw_ws_open && saw_sess_create && saw_sess_update && saw_sess_close && saw_ws_close);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_clear_limpa_historico_e_reinicia_mesma_aba() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    c.state_subscribe().await.unwrap();
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    c.session_rename(&s.session_id, "Minha Sessao").await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    c.session_prompt(&s.session_id, "ola").await.unwrap();
    let p = events_until(&mut n, is_permission_request).await;
    let pid = match &p.last().unwrap().event {
        Event::PermissionRequested { id, .. } => id.clone(),
        _ => unreachable!(),
    };
    c.permission_respond(&s.session_id, &pid, Decision::Approve).await.unwrap();
    events_until(&mut n, is_turn_finished).await;

    let new_ref = c.session_clear(&s.session_id).await.unwrap();
    assert_eq!(new_ref, s.session_ref);

    // Nao deve emitir `status: error` ao encerrar o processo antigo durante o clear.
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(120), n.recv()).await {
        if msg.method == "event" && msg.params["event"]["type"] == "status" {
            assert_ne!(msg.params["event"]["state"], "error", "clear nao deve disparar status error");
        }
    }

    // Historico anterior foi apagado: replay volta com apenas `session_started` (seq 1).
    let (c2, _n2) = connect(&d).await;
    let sub = c2.events_subscribe(&s.session_id, 0).await.unwrap();
    assert_eq!(sub.replaying, 1);
    assert_eq!(sub.last_seq, 1);

    // Assinatura ja aberta (`n`) deve voltar a receber `seq = 1, 2, 3...` apos o clear.
    c.session_prompt(&s.session_id, "apos clear").await.unwrap();
    let p2 = events_until(&mut n, is_permission_request).await;
    let pid2 = match &p2.last().unwrap().event {
        Event::PermissionRequested { id, .. } => id.clone(),
        _ => unreachable!(),
    };
    c.permission_respond(&s.session_id, &pid2, Decision::Approve).await.unwrap();
    events_until(&mut n, is_turn_finished).await;

    let list = c.session_list().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].title.as_deref(), Some("Minha Sessao"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_transfer_encadeia_previous_session_e_envia_handoff() {
    let d = start_daemon().await;
    let (c, mut n) = connect(&d).await;
    c.state_subscribe().await.unwrap();
    let s = c.session_create("scripted", &cwd()).await.unwrap();
    c.session_rename(&s.session_id, "Tarefa Handoff").await.unwrap();
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    c.session_prompt(&s.session_id, "implementar login").await.unwrap();
    let p = events_until(&mut n, is_permission_request).await;
    let pid = match &p.last().unwrap().event {
        Event::PermissionRequested { id, .. } => id.clone(),
        _ => unreachable!(),
    };
    c.permission_respond(&s.session_id, &pid, Decision::Approve).await.unwrap();
    events_until(&mut n, is_turn_finished).await;

    let res = c
        .session_transfer(luna_protocol::api::SessionTransferParams {
            session_id: s.session_id.clone(),
            cli: "scripted".into(),
            model: None,
            effort: None,
            note: Some("continue com testes".into()),
        })
        .await
        .unwrap();

    assert_ne!(res.session_id, s.session_id);
    assert_eq!(res.previous_session_id.as_deref(), Some(s.session_id.as_str()));

    let (_c2, mut n2) = connect(&d).await;
    c.events_subscribe(&res.session_id, 0).await.unwrap();
    let p2 = events_until(&mut n, is_permission_request).await;
    assert!(p2.iter().any(|e| matches!(
        &e.event,
        Event::MessageFinal { role: luna_protocol::Role::User, text, .. }
        if text.contains("implementar login") && text.contains("continue com testes")
    )));
    let pid2 = match &p2.last().unwrap().event {
        Event::PermissionRequested { id, .. } => id.clone(),
        _ => unreachable!(),
    };
    c.permission_respond(&res.session_id, &pid2, Decision::Approve).await.unwrap();
    events_until(&mut n, is_turn_finished).await;
    let _ = n2.try_recv();

    let list = c.session_list().await.unwrap();
    assert_eq!(list.len(), 2, "sessao anterior deve continuar aberta junto com a nova");
    assert!(list.iter().any(|x| x.session_id == s.session_id && x.state == luna_protocol::api::SessionState::Active));
    let nova = list.iter().find(|x| x.session_id == res.session_id).expect("nova sessao na lista");
    assert_eq!(nova.title.as_deref(), Some("Tarefa Handoff"));
}
