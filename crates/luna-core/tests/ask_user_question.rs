//! `AskUserQuestion` pelo daemon (specs/api/ipc-methods.md, `permission.respond`): aprovar sem `answers`
//! e recusado com -32006 e o pedido segue pendente; uma nova resposta com `answers` validos e aceita.
//! Usa a CLI de teste `perguntas`. Nenhuma CLI real roda.

mod common;

use common::*;
use luna_protocol::{api::error_code, Decision, Event};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

const LIMITE: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approve_sem_answers_em_ask_user_question_vira_32006_e_segue_pendente() {
    timeout(LIMITE, async {
        let d = start_daemon().await;
        let (c, mut n) = connect(&d).await;
        let s = c.session_create("perguntas", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        c.session_prompt(&s.session_id, "pergunte").await.unwrap();
        events_until(&mut n, is_permission_request).await;

        for decisao in [Decision::Approve, Decision::ApproveForSession] {
            let err = c.permission_respond(&s.session_id, "0", decisao).await.unwrap_err();
            assert_eq!(err.code(), Some(error_code::DECISION_NOT_SUPPORTED), "{decisao:?} sem answers: {err:?}");
        }
        // O pedido recusado continua pendente.
        let info = c.session_list().await.unwrap().remove(0);
        assert_eq!(info.pending_permission.as_ref().map(|p| p.id.as_str()), Some("0"));

        // Segunda resposta, agora com respostas validas: aceita e o turno termina.
        c.permission_respond_with_answers(&s.session_id, "0", Decision::Approve, Some(json!({ "Qual cor?": "Azul" })))
            .await
            .expect("approve com answers deve ser aceito");
        let resto = events_until(&mut n, is_turn_finished).await;
        assert!(resto.iter().any(|e| matches!(&e.event, Event::PermissionResolved { decision, .. } if decision == "approve")));
        assert!(matches!(resto.last().unwrap().event, Event::TurnFinished { ok: true, .. }));
    })
    .await
    .expect("o teste passou do limite de tempo");
}

fn is_turn_finished(e: &Event) -> bool {
    matches!(e, Event::TurnFinished { .. })
}
