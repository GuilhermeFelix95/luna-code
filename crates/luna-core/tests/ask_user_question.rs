//! `AskUserQuestion` pelo daemon (specs/api/ipc-methods.md, `question.respond`): evento `question_requested`,
//! `pending_question` em `session.list`, resposta invalida (-32602, segue pendente), resposta valida, segunda
//! resposta (-32004), recusa, interrupcao e replay. Usa a CLI de teste `perguntas`. Nenhuma CLI real roda.

mod common;

use common::*;
use luna_protocol::{
    api::{error_code, QuestionAnswer, QuestionRespondOutcome},
    Decision, Event, QuestionOutcome,
};
use std::time::Duration;
use tokio::time::timeout;

const LIMITE: Duration = Duration::from_secs(20);

fn resp(selected: &[u32], other: Option<&str>) -> QuestionAnswer {
    QuestionAnswer { selected: selected.to_vec(), other: other.map(str::to_string) }
}

fn respostas_validas() -> Vec<QuestionAnswer> {
    vec![resp(&[1], None), resp(&[0, 2], Some(" Extra "))]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fluxo_completo_validacao_resposta_e_segunda_resposta() {
    timeout(LIMITE, async {
        let d = start_daemon().await;
        let (c, mut n) = connect(&d).await;
        let s = c.session_create("perguntas", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        c.session_prompt(&s.session_id, "pergunte").await.unwrap();
        events_until(&mut n, is_question_request).await;

        let info = c.session_list().await.unwrap().remove(0);
        let pendente = info.pending_question.expect("pending_question deve estar preenchido");
        assert_eq!(pendente.id, "q1");
        assert_eq!(pendente.questions.len(), 2);
        assert!(info.pending_permission.is_none(), "pergunta nunca e permissao");

        // Quantidade errada, indice fora das opcoes e duas escolhas em selecao unica: -32602, segue pendente.
        let invalidas = [
            vec![resp(&[1], None)],
            vec![resp(&[9], None), resp(&[0], None)],
            vec![resp(&[0], Some("x")), resp(&[0], None)],
        ];
        for respostas in invalidas {
            let err = c.question_respond(&s.session_id, "q1", QuestionRespondOutcome::Answered, respostas).await.unwrap_err();
            assert_eq!(err.code(), Some(error_code::INVALID_PARAMS), "{err:?}");
        }
        let info = c.session_list().await.unwrap().remove(0);
        assert!(info.pending_question.is_some(), "resposta invalida nao resolve a pergunta");

        // Resposta valida: o turno termina e a pergunta sai de session.list.
        c.question_respond(&s.session_id, "q1", QuestionRespondOutcome::Answered, respostas_validas()).await.expect("resposta valida");
        let resto = events_until(&mut n, is_turn_finished).await;
        assert!(
            resto.iter().any(|e| matches!(&e.event, Event::QuestionResolved { id, outcome: QuestionOutcome::Answered } if id == "q1")),
            "{resto:?}"
        );
        assert!(!resto.iter().any(|e| matches!(e.event, Event::PermissionRequested { .. })), "AskUserQuestion nunca vira permissao");
        assert!(matches!(resto.last().unwrap().event, Event::TurnFinished { ok: true, .. }));
        assert!(c.session_list().await.unwrap()[0].pending_question.is_none());

        // Segunda resposta a mesma pergunta: -32004.
        let err = c.question_respond(&s.session_id, "q1", QuestionRespondOutcome::Answered, respostas_validas()).await.unwrap_err();
        assert_eq!(err.code(), Some(error_code::PERMISSION_NOT_FOUND), "{err:?}");
    })
    .await
    .expect("o teste passou do limite de tempo");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recusa_resolve_como_dismissed_e_nao_aceita_respostas() {
    timeout(LIMITE, async {
        let d = start_daemon().await;
        let (c, mut n) = connect(&d).await;
        let s = c.session_create("perguntas", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        c.session_prompt(&s.session_id, "pergunte").await.unwrap();
        events_until(&mut n, is_question_request).await;

        let err = c.question_respond(&s.session_id, "q1", QuestionRespondOutcome::Dismissed, respostas_validas()).await.unwrap_err();
        assert_eq!(err.code(), Some(error_code::INVALID_PARAMS), "recusa com respostas: {err:?}");
        c.question_respond(&s.session_id, "q1", QuestionRespondOutcome::Dismissed, vec![]).await.expect("recusa");

        let resto = events_until(&mut n, is_turn_finished).await;
        assert!(resto.iter().any(|e| matches!(&e.event, Event::QuestionResolved { outcome: QuestionOutcome::Dismissed, .. })));
        assert!(resto.iter().any(|e| matches!(&e.event, Event::MessageFinal { text, .. } if text == "recusado")));
    })
    .await
    .expect("o teste passou do limite de tempo");
}

/// `permission.respond` com id de pergunta da -32004 e nao resolve nada; a interrupcao cancela a pergunta.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permission_respond_nao_alcanca_pergunta_e_interrupcao_cancela() {
    timeout(LIMITE, async {
        let d = start_daemon().await;
        let (c, mut n) = connect(&d).await;
        let s = c.session_create("perguntas", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        c.session_prompt(&s.session_id, "pergunte").await.unwrap();
        events_until(&mut n, is_question_request).await;

        for decisao in [Decision::Approve, Decision::Deny] {
            let err = c.permission_respond(&s.session_id, "q1", decisao).await.unwrap_err();
            assert_eq!(err.code(), Some(error_code::PERMISSION_NOT_FOUND), "{decisao:?}: {err:?}");
        }
        assert!(c.session_list().await.unwrap()[0].pending_question.is_some(), "permission.respond nao resolve pergunta");

        c.session_interrupt(&s.session_id).await.unwrap();
        let resto = events_until(&mut n, is_turn_finished).await;
        assert!(resto.iter().any(|e| matches!(&e.event, Event::QuestionResolved { outcome: QuestionOutcome::Cancelled, .. })));
        assert!(c.session_list().await.unwrap()[0].pending_question.is_none(), "o fim do turno limpa a pergunta");
    })
    .await
    .expect("o teste passou do limite de tempo");
}

/// O replay pelo `events.subscribe` entrega a pergunta e o desfecho, ambos persistidos (com `seq`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replay_entrega_pergunta_e_desfecho_persistidos() {
    timeout(LIMITE, async {
        let d = start_daemon().await;
        let (c, mut n) = connect(&d).await;
        let s = c.session_create("perguntas", &cwd()).await.unwrap();
        c.events_subscribe(&s.session_id, 0).await.unwrap();
        c.session_prompt(&s.session_id, "pergunte").await.unwrap();
        events_until(&mut n, is_question_request).await;
        c.question_respond(&s.session_id, "q1", QuestionRespondOutcome::Answered, respostas_validas()).await.unwrap();
        events_until(&mut n, is_turn_finished).await;

        let (c2, mut n2) = connect(&d).await;
        c2.events_subscribe(&s.session_id, 0).await.unwrap();
        let replay = events_until(&mut n2, is_turn_finished).await;
        let pergunta = replay.iter().find(|e| matches!(e.event, Event::QuestionRequested { .. })).expect("question_requested no replay");
        let desfecho = replay.iter().find(|e| matches!(e.event, Event::QuestionResolved { .. })).expect("question_resolved no replay");
        assert!(pergunta.seq.is_some() && desfecho.seq.is_some(), "eventos de pergunta sao persistidos");
    })
    .await
    .expect("o teste passou do limite de tempo");
}

fn is_question_request(e: &Event) -> bool {
    matches!(e, Event::QuestionRequested { .. })
}

fn is_turn_finished(e: &Event) -> bool {
    matches!(e, Event::TurnFinished { .. })
}
