//! O cliente JSON-RPC contra um servidor falso, pela conexao real (named pipe ou socket Unix).

use luna_ipc::{
    client::{CallError, Client, ServerMessage},
    framing::{read_line, write_message, MAX_LINE_BYTES},
    Endpoint, Listener,
};
use luna_protocol::{
    api::{error_code, QuestionAnswer, QuestionRespondOutcome},
    Decision, Event, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use tokio::{io::BufReader, time::timeout};

fn unique() -> Endpoint {
    static N: AtomicU32 = AtomicU32::new(0);
    Endpoint::with_suffix(&format!("c{}x{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst))).unwrap()
}

/// Servidor falso: executa `script` em cada requisicao e depois fecha a conexao quando `script` devolve false.
async fn fake_server(ep: &Endpoint, mut handler: impl FnMut(&Value) -> Vec<Value> + Send + 'static) {
    let mut listener = Listener::bind(ep).unwrap();
    tokio::spawn(async move {
        let conn = listener.accept().await.unwrap();
        let (rd, mut wr) = tokio::io::split(conn);
        let mut rd = BufReader::new(rd);
        while let Ok(Some(line)) = read_line(&mut rd, MAX_LINE_BYTES).await {
            let req: Value = serde_json::from_str(&line).unwrap();
            let replies = handler(&req);
            if replies.is_empty() {
                return; // fecha a conexao sem responder
            }
            for r in replies {
                write_message(&mut wr, &r).await.unwrap();
            }
        }
    });
}

#[tokio::test]
async fn chamada_tipada_erro_do_daemon_e_notificacao_intercalada() {
    let ep = unique();
    fake_server(&ep, |req| {
        let id = req["id"].clone();
        match req["method"].as_str().unwrap() {
            "daemon.hello" => vec![json!({ "jsonrpc": "2.0", "id": id, "result": { "protocol_version": PROTOCOL_VERSION, "daemon_version": "9.9", "pid": 7, "sessions": 0 } })],
            "session.prompt" => vec![
                // Uma notificacao chega ANTES da resposta: nao pode se perder nem confundir as respostas.
                json!({ "jsonrpc": "2.0", "method": "event", "params": { "session_id": "s1", "seq": 5, "event": { "type": "status", "state": "idle", "detail": null } } }),
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32005, "message": "turno em andamento", "data": null } }),
            ],
            "events.subscribe" => vec![json!({ "jsonrpc": "2.0", "id": id, "result": { "replaying": 0, "first_seq": 1, "last_seq": 4, "truncated": false } })],
            other => panic!("metodo inesperado: {other}"),
        }
    })
    .await;

    let (client, mut notifs) = Client::connect(&ep).await.unwrap();
    let hello = client.hello("teste", "0.0.1").await.unwrap();
    assert_eq!((hello.daemon_version.as_str(), hello.pid), ("9.9", 7));
    assert_eq!(hello.protocol_version, PROTOCOL_VERSION, "o servidor falso deve anunciar a versao atual do contrato");

    let err = client.session_prompt("s1", "oi").await.unwrap_err();
    assert_eq!(err.code(), Some(error_code::TURN_IN_PROGRESS));
    assert!(matches!(&err, CallError::Rpc(e) if e.message == "turno em andamento"));

    let n = timeout(Duration::from_secs(5), notifs.recv()).await.unwrap().unwrap();
    match n.parse() {
        ServerMessage::Event(e) => {
            assert_eq!((e.session_id.as_str(), e.seq), ("s1", Some(5)));
            assert!(matches!(e.event, Event::Status { .. }));
        }
        outro => panic!("esperava Event, veio {outro:?}"),
    }

    let sub = client.events_subscribe("s1", 0).await.unwrap();
    assert_eq!((sub.last_seq, sub.truncated), (4, false));
}

#[tokio::test]
async fn queda_da_conexao_com_chamada_pendente_vira_closed() {
    let ep = unique();
    fake_server(&ep, |_| vec![]).await; // fecha ao receber o primeiro pedido
    let (client, mut notifs) = Client::connect(&ep).await.unwrap();
    let r = timeout(Duration::from_secs(5), client.permission_respond("s1", "0", Decision::Approve)).await.expect("nao pode travar");
    assert!(matches!(r, Err(CallError::Closed)), "veio {r:?}");
    // O canal de notificacoes tambem termina.
    assert!(timeout(Duration::from_secs(5), notifs.recv()).await.unwrap().is_none());
    // E chamadas seguintes falham rapido, sem travar.
    let r = timeout(Duration::from_secs(5), client.session_list()).await.expect("nao pode travar");
    assert!(r.is_err());
}

/// `question.respond` leva `outcome` e uma entrada em `answers` por pergunta (indices); `permission.respond` nao leva `answers`.
#[tokio::test]
async fn question_respond_envia_indices_e_permission_respond_nao_manda_answers() {
    let ep = unique();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    fake_server(&ep, move |req| {
        let _ = tx.send(req.clone());
        vec![json!({ "jsonrpc": "2.0", "id": req["id"], "result": { "ok": true } })]
    })
    .await;

    let (client, _notifs) = Client::connect(&ep).await.unwrap();
    let respostas = vec![QuestionAnswer { selected: vec![1], other: None }, QuestionAnswer { selected: vec![], other: Some("x".into()) }];
    client.question_respond("s1", "q1", QuestionRespondOutcome::Answered, respostas).await.unwrap();
    let req = timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    assert_eq!(req["method"], "question.respond");
    assert_eq!(
        req["params"],
        json!({ "session_id": "s1", "id": "q1", "outcome": "answered", "answers": [{ "selected": [1], "other": null }, { "selected": [], "other": "x" }] })
    );

    client.question_respond("s1", "q1", QuestionRespondOutcome::Dismissed, vec![]).await.unwrap();
    let req = timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    assert_eq!(req["params"]["outcome"], "dismissed");

    client.permission_respond("s1", "0", Decision::Approve).await.unwrap();
    let req = timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    assert_eq!(req["method"], "permission.respond");
    assert_eq!(req["params"], json!({ "session_id": "s1", "id": "0", "decision": "approve" }));
}

#[test]
fn notificacao_desconhecida_ou_malformada_nao_quebra() {
    use luna_ipc::client::Notification;
    let n = Notification { method: "futuro.coisa".into(), params: json!({ "x": 1 }) };
    assert!(matches!(n.clone().parse(), ServerMessage::Unknown(u) if u == n));
    let ruim = Notification { method: "event".into(), params: json!({ "session_id": 5 }) };
    assert!(matches!(ruim.parse(), ServerMessage::Unknown(_)));
}
