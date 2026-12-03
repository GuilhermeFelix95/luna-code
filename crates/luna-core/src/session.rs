//! Uma sessao: estado persistido no SQLite, adaptador vivo quando `active`, historico de eventos
//! finais com `seq` crescente sem lacunas e difusao aos assinantes (eventos volateis sem `seq`).

use crate::db::{Db, SessionRow};
use luna_adapters::{Adapter, AnyAdapter};
use luna_protocol::{
    api::{PendingPermission, PendingQuestion, SessionInfo, SessionState},
    Event, Role, State,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, Mutex as AsyncMutex};

#[derive(Debug, Clone)]
pub(crate) struct Logged {
    pub seq: u64,
    pub event: Event,
}

#[derive(Debug, Clone)]
pub(crate) enum Broadcast {
    Event { seq: Option<u64>, event: Event },
    Cleared,
    Closed,
}

struct Inner {
    workspace_id: String,
    session_ref: String,
    position: u32,
    title: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    permission_mode: String,
    previous_session_id: Option<String>,
    closed: bool,
    active: bool,
    next_seq: u64,
    status: State,
    turn_active: bool,
    pending: Option<PendingPermission>,
    /// `AskUserQuestion` aguardando resposta (`question_requested` até `question_resolved` ou fim de turno).
    /// Fila FIFO para suportar múltiplas chamadas paralelas de `AskUserQuestion`.
    pending_questions: VecDeque<PendingQuestion>,
    /// Texto acumulado da mensagem em andamento (entregue ao assinar no meio do turno).
    in_progress: Option<(String, Role, String)>,
    /// Se `true`, persiste eventos finais no SQLite; se `false`, guarda apenas em `memory_log`.
    history_enabled: bool,
    /// Log em memoria usado quando o historico persistido esta desligado para o workspace.
    memory_log: VecDeque<Logged>,
    /// Incrementado em `reset_cleared` para invalidar o `attach_pump` do processo anterior.
    generation: u64,
}

/// O que um assinante recebe ao entrar: o historico pedido e o canal ao vivo, tirados no mesmo
/// instante (sob o mesmo lock), para nao haver lacuna nem duplicata entre os dois.
pub(crate) struct Snapshot {
    pub replay: Vec<Logged>,
    pub pending_delta: Option<Event>,
    pub first_seq: u64,
    pub last_seq: u64,
    pub truncated: bool,
    pub live: broadcast::Receiver<Broadcast>,
}

pub(crate) struct Session {
    pub id: String,
    pub cli: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    adapter: AsyncMutex<Option<AnyAdapter>>,
    db: Arc<Db>,
    inner: Mutex<Inner>,
    tx: broadcast::Sender<Broadcast>,
    max_log: usize,
}

impl Session {
    pub fn new_active(
        row: SessionRow,
        adapter: AnyAdapter,
        db: Arc<Db>,
        max_log: usize,
        capacity: usize,
        history_enabled: bool,
    ) -> Arc<Self> {
        let (tx, _) = broadcast::channel(capacity);
        Arc::new(Self {
            id: row.id,
            cli: row.cli,
            cwd: row.cwd,
            worktree_path: row.worktree_path,
            adapter: AsyncMutex::new(Some(adapter)),
            db,
            inner: Mutex::new(Inner {
                workspace_id: row.workspace_id,
                session_ref: row.cli_session_id,
                position: row.position,
                title: row.title,
                model: row.model,
                effort: row.effort,
                permission_mode: row.permission_mode,
                previous_session_id: row.previous_session_id,
                closed: row.closed_at.is_some(),
                active: true,
                next_seq: 1,
                status: State::Idle,
                turn_active: false,
                pending: None,
                pending_questions: VecDeque::new(),
                in_progress: None,
                history_enabled,
                memory_log: VecDeque::new(),
                generation: 0,
            }),
            tx,
            max_log: max_log.max(1),
        })
    }

    pub fn from_stored(
        row: SessionRow,
        last_seq: u64,
        db: Arc<Db>,
        max_log: usize,
        capacity: usize,
        history_enabled: bool,
    ) -> Arc<Self> {
        let (tx, _) = broadcast::channel(capacity);
        Arc::new(Self {
            id: row.id,
            cli: row.cli,
            cwd: row.cwd,
            worktree_path: row.worktree_path,
            adapter: AsyncMutex::new(None),
            db,
            inner: Mutex::new(Inner {
                workspace_id: row.workspace_id,
                session_ref: row.cli_session_id,
                position: row.position,
                title: row.title,
                model: row.model,
                effort: row.effort,
                permission_mode: row.permission_mode,
                previous_session_id: row.previous_session_id,
                closed: row.closed_at.is_some(),
                active: false,
                next_seq: last_seq + 1,
                status: State::Idle,
                turn_active: false,
                pending: None,
                pending_questions: VecDeque::new(),
                in_progress: None,
                history_enabled,
                memory_log: VecDeque::new(),
                generation: 0,
            }),
            tx,
            max_log: max_log.max(1),
        })
    }

    pub fn set_history_enabled(&self, enabled: bool) {
        self.lock().history_enabled = enabled;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn session_ref(&self) -> String {
        self.lock().session_ref.clone()
    }

    pub fn workspace_id(&self) -> String {
        self.lock().workspace_id.clone()
    }

    pub fn position(&self) -> u32 {
        self.lock().position
    }

    pub fn set_position(&self, pos: u32) {
        self.lock().position = pos;
    }

    pub fn is_active(&self) -> bool {
        let g = self.lock();
        g.active && !g.closed
    }

    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    pub fn is_turn_active(&self) -> bool {
        self.lock().turn_active
    }

    pub fn title(&self) -> Option<String> {
        self.lock().title.clone()
    }

    pub fn model(&self) -> Option<String> {
        self.lock().model.clone()
    }

    pub fn effort(&self) -> Option<String> {
        self.lock().effort.clone()
    }

    pub fn permission_mode(&self) -> String {
        self.lock().permission_mode.clone()
    }

    pub fn previous_session_id(&self) -> Option<String> {
        self.lock().previous_session_id.clone()
    }

    pub fn set_title(&self, title: Option<String>) {
        self.lock().title = title;
    }

    pub fn set_model_effort(&self, model: Option<String>, effort: Option<String>) {
        let mut g = self.lock();
        g.model = model;
        g.effort = effort;
    }

    pub fn set_permission_mode(&self, mode: String) {
        self.lock().permission_mode = mode;
    }

    pub fn mark_closed(&self) {
        let mut g = self.lock();
        g.closed = true;
        g.active = false;
        g.turn_active = false;
        g.pending = None;
        g.pending_questions.clear();
        g.in_progress = None;
    }

    pub async fn activate(&self, adapter: AnyAdapter, session_ref: String) {
        *self.adapter.lock().await = Some(adapter);
        let mut g = self.lock();
        g.session_ref = session_ref;
        g.active = true;
        g.status = State::Idle;
        g.turn_active = false;
        g.pending = None;
        g.pending_questions.clear();
        g.in_progress = None;
    }

    pub async fn deactivate(&self) {
        if let Some(mut a) = self.adapter.lock().await.take() {
            a.close().await;
        }
        {
            let mut g = self.lock();
            g.active = false;
            g.turn_active = false;
            g.pending = None;
            g.pending_questions.clear();
            g.in_progress = None;
        }
        self.announce_closed();
    }

    /// Encerra o adaptador antigo sem anunciar fechamento da aba e reinicia com o novo processo.
    pub async fn reset_cleared(&self, new_adapter: AnyAdapter, new_ref: String) {
        {
            // Invalida o `attach_pump` do processo antigo antes de fecha-lo para nao emitir `Status::Error`.
            self.lock().generation += 1;
        }
        if let Some(mut old) = self.adapter.lock().await.replace(new_adapter) {
            old.close().await;
        }
        let mut g = self.lock();
        g.session_ref = new_ref;
        g.active = true;
        g.next_seq = 1;
        g.status = State::Idle;
        g.turn_active = false;
        g.pending = None;
        g.pending_questions.clear();
        g.in_progress = None;
        g.memory_log.clear();
        let _ = self.tx.send(Broadcast::Cleared);
    }

    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    pub async fn adapter(&self) -> tokio::sync::MutexGuard<'_, Option<AnyAdapter>> {
        self.adapter.lock().await
    }

    /// Registra um evento: apenas eventos finais ganham `seq`, vao ao SQLite e atualizam o estado;
    /// `MessageDelta` e `Raw` sao volateis (`seq: None`) e seguem somente ao vivo.
    pub fn push(&self, event: Event) {
        let mut g = self.lock();
        if !event.is_persisted() {
            if let Event::MessageDelta { id, role, text } = &event {
                match &mut g.in_progress {
                    Some((cur_id, cur_role, buf)) if cur_id == id && *cur_role == *role => buf.push_str(text),
                    slot => *slot = Some((id.clone(), *role, text.clone())),
                }
            }
            let _ = self.tx.send(Broadcast::Event { seq: None, event });
            return;
        }
        // Se o adaptador terminou o turno sem emitir `message_final`, consolida os deltas aqui.
        if matches!(event, Event::TurnFinished { .. })
            && let Some((id, role, text)) = g.in_progress.take()
            && !text.is_empty()
        {
            Self::push_persisted(&self.id, &self.db, &mut g, &self.tx, self.max_log, Event::MessageFinal { id, role, text });
        }
        Self::push_persisted(&self.id, &self.db, &mut g, &self.tx, self.max_log, event);
    }

    fn push_persisted(
        session_id: &str,
        db: &Db,
        g: &mut Inner,
        tx: &broadcast::Sender<Broadcast>,
        max_log: usize,
        event: Event,
    ) {
        match &event {
            Event::MessageFinal { id, .. } => {
                if g.in_progress.as_ref().is_some_and(|(cur, _, _)| cur == id) {
                    g.in_progress = None;
                }
            }
            Event::Status { state, .. } => {
                g.status = *state;
                if matches!(*state, State::Idle | State::Error) {
                    g.turn_active = false;
                    g.in_progress = None;
                    g.pending_questions.clear();
                }
            }
            Event::TurnFinished { .. } => {
                g.turn_active = false;
                g.pending = None;
                g.pending_questions.clear();
                g.in_progress = None;
            }
            Event::PermissionRequested { id, tool, detail, .. } => {
                g.pending = Some(PendingPermission { id: id.clone(), tool: tool.clone(), detail: detail.clone() });
            }
            Event::PermissionResolved { .. } => g.pending = None,
            Event::QuestionRequested { id, questions } => {
                if !g.pending_questions.iter().any(|q| q.id == *id) {
                    g.pending_questions.push_back(PendingQuestion { id: id.clone(), questions: questions.clone() });
                }
            }
            Event::QuestionResolved { id, .. } => {
                g.pending_questions.retain(|q| q.id != *id);
            }
            _ => {}
        }
        let seq = g.next_seq;
        g.next_seq += 1;
        if g.history_enabled {
            // Persiste no SQLite antes de entregar aos assinantes (specs/api/ipc-methods.md).
            let _ = db.append_event(session_id, seq, &event, max_log);
        } else {
            if g.memory_log.len() >= max_log {
                g.memory_log.pop_front();
            }
            g.memory_log.push_back(Logged { seq, event: event.clone() });
        }
        let _ = tx.send(Broadcast::Event { seq: Some(seq), event });
    }

    /// Marca o inicio de um turno. `false` se ja havia um em andamento.
    pub fn begin_turn(&self) -> bool {
        let mut g = self.lock();
        if !g.active || g.closed {
            return false;
        }
        !std::mem::replace(&mut g.turn_active, true)
    }

    /// Desfaz `begin_turn` quando a CLI recusou o prompt.
    pub fn abort_turn(&self) {
        self.lock().turn_active = false;
    }

    pub fn info(&self) -> SessionInfo {
        let g = self.lock();
        SessionInfo {
            session_id: self.id.clone(),
            workspace_id: g.workspace_id.clone(),
            cli: self.cli.clone(),
            cwd: self.cwd.clone(),
            worktree_path: self.worktree_path.clone(),
            session_ref: g.session_ref.clone(),
            state: if g.active { SessionState::Active } else { SessionState::Inactive },
            status: if g.active { Some(g.status) } else { None },
            position: g.position,
            title: g.title.clone(),
            model: g.model.clone(),
            effort: g.effort.clone(),
            permission_mode: g.permission_mode.clone(),
            previous_session_id: g.previous_session_id.clone(),
            last_seq: g.next_seq - 1,
            turn_active: g.turn_active,
            pending_permission: g.pending.clone(),
            pending_question: g.pending_questions.front().cloned(),
        }
    }

    pub fn subscribe(&self, from: u64) -> Snapshot {
        let g = self.lock();
        let (stored, db_first, db_last) = self.db.load_events(&self.id, from).unwrap_or((vec![], g.next_seq, g.next_seq - 1));
        let mut replay: Vec<Logged> = stored.into_iter().map(|e| Logged { seq: e.seq, event: e.event }).collect();
        let mem_first = g.memory_log.front().map(|e| e.seq);
        let mem_last = g.memory_log.back().map(|e| e.seq);
        for entry in &g.memory_log {
            if entry.seq > from {
                replay.push(entry.clone());
            }
        }
        replay.sort_by_key(|e| e.seq);
        replay.dedup_by_key(|e| e.seq);
        let first_seq = match (db_last > 0, mem_first) {
            (true, Some(mf)) => db_first.min(mf),
            (true, None) => db_first,
            (false, Some(mf)) => mf,
            (false, None) => g.next_seq,
        };
        let last_seq = match (db_last > 0, mem_last) {
            (true, Some(ml)) => db_last.max(ml),
            (true, None) => db_last,
            (false, Some(ml)) => ml,
            (false, None) => g.next_seq - 1,
        };
        let pending_delta = g.in_progress.as_ref().map(|(id, role, text)| Event::MessageDelta {
            id: id.clone(),
            role: *role,
            text: text.clone(),
        });
        Snapshot {
            replay,
            pending_delta,
            first_seq,
            last_seq,
            truncated: from + 1 < first_seq,
            live: self.tx.subscribe(),
        }
    }

    /// Avisa os assinantes de que o processo desta sessao terminou.
    pub fn announce_closed(&self) {
        let _g = self.lock();
        let _ = self.tx.send(Broadcast::Closed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_adapters::{Script, ScriptedAdapter};

    fn session(max_log: usize) -> Arc<Session> {
        let db = Arc::new(Db::open(None).unwrap());
        let (a, _rx) = ScriptedAdapter::new("scripted", "/p", Script { session_ref: "r".into(), turns: vec![] });
        let row = SessionRow {
            id: "s1".into(),
            workspace_id: "w1".into(),
            cli: "scripted".into(),
            cli_session_id: "r".into(),
            cwd: "/p".into(),
            worktree_path: None,
            title: None,
            model: None,
            effort: None,
            permission_mode: "allow_all".into(),
            previous_session_id: None,
            position: 0,
            created_at: 0,
            closed_at: None,
        };
        Session::new_active(row, a.into(), db, max_log, 64, true)
    }

    fn texto(n: u32) -> Event {
        Event::Status { state: State::Working, detail: Some(format!("s{n}")) }
    }

    #[test]
    fn seq_comeca_em_1_e_nao_tem_lacunas() {
        let s = session(100);
        for i in 0..5 {
            s.push(texto(i));
        }
        let snap = s.subscribe(0);
        assert_eq!(snap.replay.iter().map(|l| l.seq).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
        assert_eq!((snap.first_seq, snap.last_seq, snap.truncated), (1, 5, false));
    }

    #[test]
    fn reanexar_com_from_entrega_so_o_que_falta() {
        let s = session(100);
        for i in 0..5 {
            s.push(texto(i));
        }
        let snap = s.subscribe(3);
        assert_eq!(snap.replay.iter().map(|l| l.seq).collect::<Vec<_>>(), vec![4, 5]);
        assert!(s.subscribe(5).replay.is_empty());
        assert!(s.subscribe(99).replay.is_empty(), "from alem do fim nao quebra");
    }

    #[test]
    fn historico_alem_do_limite_e_descartado_e_marcado_como_truncado() {
        let s = session(3);
        for i in 0..10 {
            s.push(texto(i));
        }
        let snap = s.subscribe(0);
        assert_eq!(snap.replay.iter().map(|l| l.seq).collect::<Vec<_>>(), vec![8, 9, 10], "guarda os 3 mais recentes");
        assert_eq!((snap.first_seq, snap.last_seq, snap.truncated), (8, 10, true));
        assert!(!s.subscribe(7).truncated, "from = first_seq - 1 nao perde nada");
        assert!(s.subscribe(6).truncated);
        s.push(texto(99));
        assert_eq!(s.info().last_seq, 11);
    }

    #[test]
    fn estado_derivado_dos_eventos() {
        let s = session(100);
        assert_eq!(s.info().status, Some(State::Idle));
        assert!(s.begin_turn());
        assert!(!s.begin_turn(), "segundo turno enquanto um esta ativo e recusado");
        s.push(Event::Status { state: State::Working, detail: None });
        s.push(Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a".into(), options: vec![] });
        s.push(Event::Status { state: State::WaitingPermission, detail: None });
        let i = s.info();
        assert_eq!((i.status, i.turn_active), (Some(State::WaitingPermission), true));
        assert_eq!(i.pending_permission.as_ref().map(|p| p.id.as_str()), Some("0"));
        s.push(Event::PermissionResolved { id: "0".into(), decision: "approve".into() });
        assert!(s.info().pending_permission.is_none());
        s.push(Event::TurnFinished { ok: true, error: None });
        s.push(Event::Status { state: State::Idle, detail: None });
        let i = s.info();
        assert_eq!((i.status, i.turn_active), (Some(State::Idle), false));
        assert!(s.begin_turn(), "depois do turno, um novo pode comecar");
    }

    #[test]
    fn a_cli_morrer_libera_o_turno_e_o_pedido_pendente_some_no_fim_do_turno() {
        let s = session(100);
        s.begin_turn();
        s.push(Event::PermissionRequested { id: "0".into(), tool: "t".into(), detail: "d".into(), options: vec![] });
        s.push(Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) });
        assert!(!s.info().turn_active, "turno liberado: a CLI nao vai mais terminar");
        s.begin_turn();
        s.push(Event::TurnFinished { ok: false, error: Some("x".into()) });
        assert!(s.info().pending_permission.is_none(), "fim de turno limpa o pedido pendente");
    }

    /// `pending_question` acompanha `question_requested`/`question_resolved` e some no fim do turno. Nunca vira `pending_permission`.
    #[test]
    fn pergunta_pendente_aparece_em_info_e_some_ao_resolver_ou_no_fim_do_turno() {
        use luna_protocol::{api::PendingQuestion, Question, QuestionOutcome};
        let s = session(100);
        s.begin_turn();
        let questions = vec![Question { header: "Cor".into(), question: "Qual?".into(), options: vec![], multi_select: false }];
        s.push(Event::QuestionRequested { id: "q1".into(), questions: questions.clone() });
        let i = s.info();
        assert_eq!(i.pending_question, Some(PendingQuestion { id: "q1".into(), questions: questions.clone() }));
        assert!(i.pending_permission.is_none(), "pergunta nunca e permissao");
        s.push(Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Answered });
        assert!(s.info().pending_question.is_none());
        s.push(Event::QuestionRequested { id: "q2".into(), questions });
        s.push(Event::TurnFinished { ok: false, error: Some("x".into()) });
        assert!(s.info().pending_question.is_none(), "fim de turno limpa a pergunta pendente");
    }

    /// Status de erro encerra o turno: a pergunta que ficou sem resposta nao pode continuar pendente.
    #[test]
    fn status_de_erro_limpa_a_pergunta_pendente() {
        use luna_protocol::Question;
        let s = session(100);
        s.begin_turn();
        let questions = vec![Question { header: "Cor".into(), question: "Qual?".into(), options: vec![], multi_select: false }];
        s.push(Event::QuestionRequested { id: "q1".into(), questions });
        assert!(s.info().pending_question.is_some());
        s.push(Event::Status { state: State::Error, detail: Some("o processo da CLI encerrou".into()) });
        assert!(s.info().pending_question.is_none(), "erro da sessao limpa a pergunta pendente");
    }

    #[test]
    fn abort_turn_desfaz_o_inicio() {
        let s = session(10);
        assert!(s.begin_turn());
        s.abort_turn();
        assert!(s.begin_turn());
    }

    #[test]
    fn historico_e_ao_vivo_nao_perdem_nem_duplicam() {
        let s = session(100);
        s.push(texto(1));
        let mut snap = s.subscribe(0);
        s.push(texto(2));
        assert_eq!(snap.replay.len(), 1);
        match snap.live.try_recv().unwrap() {
            Broadcast::Event { seq: Some(2), .. } => {}
            other => panic!("esperava seq 2, veio {other:?}"),
        }
        assert!(snap.live.try_recv().is_err(), "nada alem do seq 2");
    }
}
