//! Adaptador roteirizado: nao lanca CLI nenhuma, reproduz turnos pre-definidos. Serve para testar o
//! daemon e os clientes de forma deterministica (no CI nao ha CLIs instaladas) e para demonstracoes.
//!
//! O roteiro tem uma lista de turnos; cada `prompt` consome o proximo. Um turno e uma lista de
//! passos: emitir um evento, pausar ou pedir permissao e esperar a decisao do usuario.

use crate::{question, Adapter, Error, Result};
use luna_protocol::{
    api::{QuestionAnswer, QuestionRespondOutcome},
    Decision, Event, Question, QuestionOutcome, State,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone)]
pub enum Step {
    Emit(Event),
    Sleep(Duration),
    /// Emite `permission_requested` e espera `respond_permission`. Aprovar emite `approved`; negar, `denied`;
    /// cancelar emite `denied` e termina o turno com erro.
    AskPermission { id: String, tool: String, detail: String, approved: Vec<Event>, denied: Vec<Event> },
    /// Emite `question_requested` e espera `respond_question` (validada como no adaptador Claude). Responder emite
    /// `answered` ou `dismissed`; interromper emite `question_resolved` `cancelled` e termina o turno com erro.
    AskQuestion { id: String, questions: Vec<Question>, answered: Vec<Event>, dismissed: Vec<Event> },
}

#[derive(Debug, Clone, Default)]
pub struct Turn {
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone)]
pub struct Script {
    pub session_ref: String,
    pub turns: Vec<Turn>,
}

struct PendingDecision {
    id: String,
    tx: oneshot::Sender<Decision>,
}

struct PendingQuestion {
    id: String,
    questions: Vec<Question>,
    tx: oneshot::Sender<QuestionOutcome>,
}

/// Pedidos aguardando o usuario. Permissao e pergunta têm slots separados: `permission.respond` nunca alcança uma pergunta.
#[derive(Default)]
struct Pending {
    perm: Mutex<Option<PendingDecision>>,
    question: Mutex<Option<PendingQuestion>>,
}

pub struct ScriptedAdapter {
    cli: String,
    cwd: String,
    script: Script,
    tx: mpsc::Sender<Event>,
    started: bool,
    next_turn: usize,
    running: Arc<AtomicBool>,
    pending: Arc<Pending>,
}

impl ScriptedAdapter {
    pub fn new(cli: &str, cwd: &str, script: Script) -> (Self, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel(1024);
        let adapter = Self {
            cli: cli.into(),
            cwd: cwd.into(),
            script,
            tx,
            started: false,
            next_turn: 0,
            running: Arc::new(AtomicBool::new(false)),
            pending: Arc::default(),
        };
        (adapter, rx)
    }

    async fn announce(&mut self) -> String {
        self.started = true;
        let r = self.script.session_ref.clone();
        let _ = self.tx.send(Event::SessionStarted { cli: self.cli.clone(), session_ref: r.clone(), cwd: self.cwd.clone() }).await;
        r
    }
}

impl Adapter for ScriptedAdapter {
    async fn start(&mut self) -> Result<String> {
        Ok(self.announce().await)
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        if session_ref != self.script.session_ref {
            return Err(Error::Unsupported(format!("sessao desconhecida: {session_ref}")));
        }
        Ok(self.announce().await)
    }

    async fn prompt(&mut self, _text: &str) -> Result<()> {
        if !self.started {
            return Err(Error::State("sessao nao iniciada".into()));
        }
        if self.running.swap(true, Ordering::SeqCst) {
            return Err(Error::State("ja existe um turno em andamento".into()));
        }
        let Some(turn) = self.script.turns.get(self.next_turn).cloned() else {
            self.running.store(false, Ordering::SeqCst);
            return Err(Error::State("nao ha turno roteirizado para este prompt".into()));
        };
        self.next_turn += 1;
        let (tx, running, pending) = (self.tx.clone(), self.running.clone(), self.pending.clone());
        tokio::spawn(async move {
            let ok = run_turn(turn, &tx, &pending).await;
            let _ = tx.send(Event::TurnFinished { ok: ok.is_none(), error: ok }).await;
            let _ = tx.send(Event::Status { state: State::Idle, detail: None }).await;
            running.store(false, Ordering::SeqCst);
        });
        // Como uma CLI real (escrita no stdin), cede o controle antes de devolver: os eventos do turno podem ser
        // gravados antes de `prompt` voltar ao chamador. Sem isto a ordem de chamada nao se manifesta.
        tokio::task::yield_now().await;
        Ok(())
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        let mut slot = self.pending.perm.lock().unwrap_or_else(|e| e.into_inner());
        match slot.take() {
            Some(p) if p.id == id => {
                let _ = p.tx.send(decision);
                Ok(())
            }
            other => {
                *slot = other;
                Err(Error::State(format!("pedido de permissao desconhecido: {id}")))
            }
        }
    }

    /// Mesma validacao do adaptador Claude (`question::validate`): resposta invalida devolve erro e a pergunta segue pendente.
    async fn respond_question(&mut self, id: &str, outcome: QuestionRespondOutcome, answers: &[QuestionAnswer]) -> Result<()> {
        let mut slot = self.pending.question.lock().unwrap_or_else(|e| e.into_inner());
        match slot.take() {
            Some(p) if p.id == id => {
                if let Err(e) = question::validate(&p.questions, outcome, answers) {
                    *slot = Some(p);
                    return Err(e);
                }
                let desfecho = match outcome {
                    QuestionRespondOutcome::Answered => QuestionOutcome::Answered,
                    QuestionRespondOutcome::Dismissed => QuestionOutcome::Dismissed,
                };
                let _ = p.tx.send(desfecho);
                Ok(())
            }
            other => {
                *slot = other;
                Err(Error::State(format!("pergunta desconhecida: {id}")))
            }
        }
    }

    async fn set_model(&mut self, _model: &str, _effort: Option<&str>) -> Result<()> {
        if !self.started {
            return Err(Error::State("sessao nao iniciada".into()));
        }
        Ok(())
    }

    async fn set_permission_mode(&mut self, _mode: &str) -> Result<()> {
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<()> {
        let pending = self.pending.perm.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(p) = pending {
            let _ = p.tx.send(Decision::Cancel);
        }
        let question = self.pending.question.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(p) = question {
            let _ = p.tx.send(QuestionOutcome::Cancelled);
        }
        Ok(())
    }

    async fn close(&mut self) {
        // Soltar os pedidos pendentes faz o turno em andamento parar.
        self.pending.perm.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.pending.question.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// Executa os passos de um turno. Devolve `Some(erro)` se o turno terminou com falha.
async fn run_turn(turn: Turn, tx: &mpsc::Sender<Event>, pending: &Pending) -> Option<String> {
    let _ = tx.send(Event::Status { state: State::Working, detail: None }).await;
    for step in turn.steps {
        match step {
            Step::Emit(ev) => {
                let _ = tx.send(ev).await;
            }
            Step::Sleep(d) => tokio::time::sleep(d).await,
            Step::AskPermission { id, tool, detail, approved, denied } => {
                let (dtx, drx) = oneshot::channel();
                *pending.perm.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingDecision { id: id.clone(), tx: dtx });
                let options = ["approve", "approve_session", "deny", "cancel"].map(String::from).to_vec();
                let _ = tx.send(Event::PermissionRequested { id: id.clone(), tool, detail, options }).await;
                let _ = tx.send(Event::Status { state: State::WaitingPermission, detail: None }).await;
                let Ok(decision) = drx.await else { return Some("sessao encerrada".into()) };
                let _ = tx.send(Event::PermissionResolved { id, decision: decision.as_str().into() }).await;
                let _ = tx.send(Event::Status { state: State::Working, detail: None }).await;
                let follow = if matches!(decision, Decision::Approve | Decision::ApproveForSession) { approved } else { denied };
                for ev in follow {
                    let _ = tx.send(ev).await;
                }
                if decision == Decision::Cancel {
                    return Some("cancelled".into());
                }
            }
            Step::AskQuestion { id, questions, answered, dismissed } => {
                let (qtx, qrx) = oneshot::channel();
                *pending.question.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(PendingQuestion { id: id.clone(), questions: questions.clone(), tx: qtx });
                let _ = tx.send(Event::QuestionRequested { id: id.clone(), questions }).await;
                let _ = tx.send(Event::Status { state: State::WaitingPermission, detail: None }).await;
                let Ok(outcome) = qrx.await else { return Some("sessao encerrada".into()) };
                let _ = tx.send(Event::QuestionResolved { id, outcome }).await;
                let _ = tx.send(Event::Status { state: State::Working, detail: None }).await;
                let follow = match outcome {
                    QuestionOutcome::Answered => answered,
                    QuestionOutcome::Dismissed => dismissed,
                    QuestionOutcome::Cancelled => vec![],
                };
                for ev in follow {
                    let _ = tx.send(ev).await;
                }
                if outcome == QuestionOutcome::Cancelled {
                    return Some("cancelled".into());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_protocol::{
        api::{QuestionAnswer, QuestionRespondOutcome},
        Question, QuestionOption, QuestionOutcome, Role,
    };
    use serde_json::json;

    fn texto(s: &str) -> Step {
        Step::Emit(Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: s.into() })
    }

    fn ask() -> Step {
        Step::AskPermission {
            id: "0".into(),
            tool: "edit".into(),
            detail: "a.txt".into(),
            approved: vec![Event::ToolFinished { id: "t".into(), status: "completed".into(), output: None }],
            denied: vec![Event::ToolFinished { id: "t".into(), status: "failed".into(), output: None }],
        }
    }

    async fn colher(rx: &mut mpsc::Receiver<Event>, ate_turn_finished: bool) -> Vec<Event> {
        let mut v = vec![];
        while let Some(e) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("evento nao veio") {
            let fim = matches!(e, Event::Status { state: State::Idle, .. });
            v.push(e);
            if ate_turn_finished && fim {
                break;
            }
        }
        v
    }

    #[tokio::test]
    async fn turno_simples() {
        let script = Script { session_ref: "ses_1".into(), turns: vec![Turn { steps: vec![texto("oi")] }] };
        let (mut a, mut rx) = ScriptedAdapter::new("scripted", "/p", script);
        assert_eq!(a.start().await.unwrap(), "ses_1");
        a.prompt("x").await.unwrap();
        let ev = colher(&mut rx, true).await;
        assert!(matches!(ev[0], Event::SessionStarted { .. }));
        assert!(ev.contains(&Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "oi".into() }));
        assert_eq!(ev[ev.len() - 2], Event::TurnFinished { ok: true, error: None });
    }

    #[tokio::test]
    async fn permissao_aprovada_e_negada_seguem_caminhos_diferentes() {
        for (decisao, status) in [(Decision::Approve, "completed"), (Decision::Deny, "failed")] {
            let script = Script { session_ref: "r".into(), turns: vec![Turn { steps: vec![ask()] }] };
            let (mut a, mut rx) = ScriptedAdapter::new("scripted", "/p", script);
            a.start().await.unwrap();
            a.prompt("x").await.unwrap();
            // espera o pedido
            loop {
                if matches!(rx.recv().await.unwrap(), Event::PermissionRequested { .. }) {
                    break;
                }
            }
            a.respond_permission("0", decisao).await.unwrap();
            let ev = colher(&mut rx, true).await;
            assert!(ev.iter().any(|e| matches!(e, Event::ToolFinished { status: s, .. } if s == status)), "{decisao:?}: {ev:?}");
            assert!(ev.contains(&Event::TurnFinished { ok: true, error: None }));
        }
    }

    #[tokio::test]
    async fn cancelar_termina_o_turno_com_erro() {
        let script = Script { session_ref: "r".into(), turns: vec![Turn { steps: vec![ask()] }] };
        let (mut a, mut rx) = ScriptedAdapter::new("scripted", "/p", script);
        a.start().await.unwrap();
        a.prompt("x").await.unwrap();
        while !matches!(rx.recv().await.unwrap(), Event::PermissionRequested { .. }) {}
        a.interrupt().await.unwrap();
        let ev = colher(&mut rx, true).await;
        assert!(ev.contains(&Event::TurnFinished { ok: false, error: Some("cancelled".into()) }), "{ev:?}");
    }

    #[tokio::test]
    async fn um_turno_por_vez_e_erros_de_estado() {
        let script = Script { session_ref: "r".into(), turns: vec![Turn { steps: vec![ask()] }] };
        let (mut a, _rx) = ScriptedAdapter::new("scripted", "/p", script);
        assert!(matches!(a.prompt("x").await, Err(Error::State(_))), "prompt antes de start");
        a.start().await.unwrap();
        a.prompt("x").await.unwrap();
        assert!(matches!(a.prompt("y").await, Err(Error::State(_))), "segundo prompt com turno em andamento");
        assert!(matches!(a.respond_permission("id-errado", Decision::Approve).await, Err(Error::State(_))));
    }

    #[tokio::test]
    async fn sem_turno_roteirizado_e_erro_e_resume_confere_a_referencia() {
        let script = Script { session_ref: "ref".into(), turns: vec![] };
        let (mut a, _rx) = ScriptedAdapter::new("scripted", "/p", script);
        assert!(matches!(a.resume("outra").await, Err(Error::Unsupported(_))));
        a.resume("ref").await.unwrap();
        assert!(matches!(a.prompt("x").await, Err(Error::State(_))));
        // o estado nao fica preso em "turno em andamento"
        assert!(matches!(a.prompt("x").await, Err(Error::State(m)) if m.contains("roteirizado")));
        let _ = json!({});
    }

    fn pergunta_passo() -> Step {
        Step::AskQuestion {
            id: "q1".into(),
            questions: vec![Question {
                header: String::new(),
                question: "Qual?".into(),
                options: vec![QuestionOption { label: "A".into(), description: String::new() }, QuestionOption { label: "B".into(), description: String::new() }],
                multi_select: false,
            }],
            answered: vec![Event::MessageFinal { id: "r".into(), role: Role::Assistant, text: "respondida".into() }],
            dismissed: vec![Event::MessageFinal { id: "r".into(), role: Role::Assistant, text: "recusada".into() }],
        }
    }

    async fn turno_com_pergunta() -> (ScriptedAdapter, mpsc::Receiver<Event>) {
        let script = Script { session_ref: "r".into(), turns: vec![Turn { steps: vec![pergunta_passo()] }] };
        let (mut a, mut rx) = ScriptedAdapter::new("scripted", "/p", script);
        a.start().await.unwrap();
        a.prompt("x").await.unwrap();
        while !matches!(rx.recv().await.unwrap(), Event::QuestionRequested { .. }) {}
        (a, rx)
    }

    /// Pergunta roteirizada: resposta inválida não libera o turno; a válida segue o caminho `answered`.
    #[tokio::test]
    async fn pergunta_com_resposta_invalida_segue_pendente_e_a_valida_segue_o_turno() {
        let (mut a, mut rx) = turno_com_pergunta().await;
        let ruim = a.respond_question("q1", QuestionRespondOutcome::Answered, &[]).await;
        assert!(matches!(ruim, Err(Error::InvalidAnswer(_))), "{ruim:?}");
        let boa = vec![QuestionAnswer { selected: vec![0], other: None }];
        a.respond_question("q1", QuestionRespondOutcome::Answered, &boa).await.unwrap();
        let ev = colher(&mut rx, true).await;
        assert!(ev.contains(&Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Answered }), "{ev:?}");
        assert!(ev.contains(&Event::MessageFinal { id: "r".into(), role: Role::Assistant, text: "respondida".into() }));
        assert!(!ev.iter().any(|e| matches!(e, Event::PermissionRequested { .. })));
    }

    /// `permission.respond` com id de pergunta é erro de estado: nunca aprova.
    #[tokio::test]
    async fn permission_respond_com_id_de_pergunta_da_erro() {
        let (mut a, _rx) = turno_com_pergunta().await;
        assert!(matches!(a.respond_permission("q1", Decision::Approve).await, Err(Error::State(_))));
    }

    /// Recusa resolve como `dismissed`; interromper o turno com a pergunta pendente resolve como `cancelled`.
    #[tokio::test]
    async fn recusa_e_interrupcao_resolvem_a_pergunta() {
        let (mut a, mut rx) = turno_com_pergunta().await;
        a.respond_question("q1", QuestionRespondOutcome::Dismissed, &[]).await.unwrap();
        let ev = colher(&mut rx, true).await;
        assert!(ev.contains(&Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Dismissed }), "{ev:?}");
        assert!(ev.contains(&Event::MessageFinal { id: "r".into(), role: Role::Assistant, text: "recusada".into() }));

        let (mut a, mut rx) = turno_com_pergunta().await;
        a.interrupt().await.unwrap();
        let ev = colher(&mut rx, true).await;
        assert!(ev.contains(&Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Cancelled }), "{ev:?}");
        assert!(ev.contains(&Event::TurnFinished { ok: false, error: Some("cancelled".into()) }));
    }
}
