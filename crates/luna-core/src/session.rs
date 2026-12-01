//! Uma sessao: o adaptador da CLI, o historico de eventos e o estado derivado deles. Os eventos
//! ganham `seq` crescente sem lacunas (a partir de 1) e sao difundidos aos assinantes.

use luna_adapters::AnyAdapter;
use luna_protocol::{
    api::{PendingPermission, SessionInfo, SessionState},
    Event, State,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub(crate) struct Logged {
    pub seq: u64,
    pub event: Event,
}

#[derive(Debug, Clone)]
pub(crate) enum Broadcast {
    Event(Logged),
    Closed,
}

struct Inner {
    log: VecDeque<Logged>,
    next_seq: u64,
    status: State,
    turn_active: bool,
    pending: Option<PendingPermission>,
}

/// O que um assinante recebe ao entrar: o historico pedido e o canal ao vivo, tirados no mesmo
/// instante (sob o mesmo lock), para nao haver lacuna nem duplicata entre os dois.
pub(crate) struct Snapshot {
    pub replay: Vec<Logged>,
    pub first_seq: u64,
    pub last_seq: u64,
    pub truncated: bool,
    pub live: broadcast::Receiver<Broadcast>,
}

pub(crate) struct Session {
    pub id: String,
    pub cli: String,
    pub cwd: String,
    pub session_ref: String,
    pub adapter: tokio::sync::Mutex<AnyAdapter>,
    inner: Mutex<Inner>,
    tx: broadcast::Sender<Broadcast>,
    max_log: usize,
}

impl Session {
    pub fn new(id: String, cli: String, cwd: String, session_ref: String, adapter: AnyAdapter, max_log: usize, capacity: usize) -> Arc<Self> {
        let (tx, _) = broadcast::channel(capacity);
        Arc::new(Self {
            id,
            cli,
            cwd,
            session_ref,
            adapter: tokio::sync::Mutex::new(adapter),
            inner: Mutex::new(Inner { log: VecDeque::new(), next_seq: 1, status: State::Idle, turn_active: false, pending: None }),
            tx,
            max_log: max_log.max(1),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registra um evento: numera, atualiza o estado derivado, guarda e difunde.
    pub fn push(&self, event: Event) {
        let mut g = self.lock();
        match &event {
            Event::Status { state, .. } => {
                g.status = *state;
                // A CLI morreu: o turno nao pode mais terminar sozinho.
                if *state == State::Error {
                    g.turn_active = false;
                }
            }
            Event::TurnFinished { .. } => {
                g.turn_active = false;
                g.pending = None;
            }
            Event::PermissionRequested { id, tool, detail, .. } => {
                g.pending = Some(PendingPermission { id: id.clone(), tool: tool.clone(), detail: detail.clone() });
            }
            Event::PermissionResolved { .. } => g.pending = None,
            _ => {}
        }
        let logged = Logged { seq: g.next_seq, event };
        g.next_seq += 1;
        g.log.push_back(logged.clone());
        while g.log.len() > self.max_log {
            g.log.pop_front();
        }
        // O envio acontece com o lock: quem assina (tambem sob o lock) nunca perde nem duplica eventos.
        let _ = self.tx.send(Broadcast::Event(logged));
    }

    /// Marca o inicio de um turno. `false` se ja havia um em andamento.
    pub fn begin_turn(&self) -> bool {
        let mut g = self.lock();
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
            cli: self.cli.clone(),
            cwd: self.cwd.clone(),
            session_ref: self.session_ref.clone(),
            state: SessionState::Active,
            status: g.status,
            last_seq: g.next_seq - 1,
            turn_active: g.turn_active,
            pending_permission: g.pending.clone(),
        }
    }

    pub fn subscribe(&self, from: u64) -> Snapshot {
        let g = self.lock();
        let first_seq = g.log.front().map(|l| l.seq).unwrap_or(g.next_seq);
        Snapshot {
            replay: g.log.iter().filter(|l| l.seq > from).cloned().collect(),
            first_seq,
            last_seq: g.next_seq - 1,
            truncated: from + 1 < first_seq,
            live: self.tx.subscribe(),
        }
    }

    /// Avisa os assinantes de que a sessao terminou.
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
        let (a, _rx) = ScriptedAdapter::new("scripted", "/p", Script { session_ref: "r".into(), turns: vec![] });
        Session::new("s1".into(), "scripted".into(), "/p".into(), "r".into(), a.into(), max_log, 64)
    }

    fn texto(n: u32) -> Event {
        Event::Raw { cli: "x".into(), payload: serde_json::json!({ "n": n }) }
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
        // O seq continua crescendo: nao reinicia.
        s.push(texto(99));
        assert_eq!(s.info().last_seq, 11);
    }

    #[test]
    fn estado_derivado_dos_eventos() {
        let s = session(100);
        assert_eq!(s.info().status, State::Idle);
        assert!(s.begin_turn());
        assert!(!s.begin_turn(), "segundo turno enquanto um esta ativo e recusado");
        s.push(Event::Status { state: State::Working, detail: None });
        s.push(Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a".into(), options: vec![] });
        s.push(Event::Status { state: State::WaitingPermission, detail: None });
        let i = s.info();
        assert_eq!((i.status, i.turn_active), (State::WaitingPermission, true));
        assert_eq!(i.pending_permission.as_ref().map(|p| p.id.as_str()), Some("0"));
        s.push(Event::PermissionResolved { id: "0".into(), decision: "approve".into() });
        assert!(s.info().pending_permission.is_none());
        s.push(Event::TurnFinished { ok: true, error: None });
        s.push(Event::Status { state: State::Idle, detail: None });
        let i = s.info();
        assert_eq!((i.status, i.turn_active), (State::Idle, false));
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
            Broadcast::Event(l) => assert_eq!(l.seq, 2),
            Broadcast::Closed => panic!("nao era para fechar"),
        }
        assert!(snap.live.try_recv().is_err(), "nada alem do seq 2");
    }
}
