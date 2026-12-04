//! Notificações da Luna (P13): aviso do Windows e som embutido.
//! A lógica (eventos, textos, decisão, anti-replay, coalescência) é pura e testada em qualquer SO.
//! Só `aumid`, `toast` e `sound` tocam o SO, e fora do Windows viram no-op.

mod aumid;
mod decisao;
mod evento;
mod sound;
pub(crate) mod toast;

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub use aumid::inicia_registro;
pub use decisao::{aplica, decide, resultado_do_teste, Acao, Saidas};
pub use evento::{evento_de, linha2, titulo, NotifyEvent, EVENTOS};

/// Intervalo de coalescência: no máximo um aviso por sessão e evento nesse intervalo.
/// Padrão, revisável (`specs/ui/design.md`, notificações).
pub const COALESCENCIA: Duration = Duration::from_secs(1);

/// Saídas reais: aviso do Windows e som da Luna.
pub struct Reais;

impl Saidas for Reais {
    fn toast(&self, titulo: &str, linha2: &str) {
        if let Err(e) = toast::mostra(titulo, linha2) {
            eprintln!("notificacao: {e}");
        }
    }

    fn som(&self) {
        sound::toca();
    }
}

/// Executa a ação em thread de fundo; não bloqueia a UI. `Nada` não cria thread.
pub fn dispara(acao: Acao, titulo: &str, linha2: &str) {
    if acao == Acao::Nada {
        return;
    }
    let (titulo, linha2) = (titulo.to_string(), linha2.to_string());
    std::thread::spawn(move || aplica(acao, &titulo, &linha2, &Reais));
}

/// Decide quais eventos ao vivo notificam.
///
/// **Replay vs. ao vivo (critério anti-replay):** ao assinar uma sessão, o daemon reenvia todo o
/// histórico persistido (`events.subscribe` com `from = 0`) como notificações `event`, com `seq`.
/// A UI conhece, no snapshot em que aprende a sessão (`session.list`, `workspace.open`, resume,
/// criação), o `last_seq` dela. Eventos com `seq` até esse limite são histórico e não avisam;
/// só `seq` maior é ao vivo. Eventos voláteis (`seq` nulo) não são evento de aviso.
#[derive(Default)]
pub struct Notificador {
    /// `last_seq` da sessão no último snapshot que a UI recebeu dela.
    limites: HashMap<String, u64>,
    /// Último aviso por (sessão, evento), para a coalescência.
    ultimo: HashMap<(String, NotifyEvent), Instant>,
}

impl Notificador {
    /// Registra o `last_seq` do snapshot de uma sessão (início, reabertura, retomada ou criação).
    pub fn registra_snapshot(&mut self, sessao: &str, last_seq: u64) {
        self.limites.insert(sessao.to_string(), last_seq);
    }

    /// `true` se o evento deve avisar agora. Sessão sem snapshot registrado nunca avisa.
    pub fn deve_avisar(&mut self, sessao: &str, seq: Option<u64>, evento: NotifyEvent, agora: Instant) -> bool {
        let Some(&limite) = self.limites.get(sessao) else {
            return false;
        };
        if !seq.is_some_and(|s| s > limite) {
            return false;
        }
        let chave = (sessao.to_string(), evento);
        if self.ultimo.get(&chave).is_some_and(|t| agora.saturating_duration_since(*t) < COALESCENCIA) {
            return false;
        }
        self.ultimo.insert(chave, agora);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historico_reenviado_no_subscribe_nao_avisa() {
        let mut n = Notificador::default();
        n.registra_snapshot("s1", 5);
        let agora = Instant::now();
        // seq 1..=5 são o replay do histórico que já existia no snapshot.
        for seq in 1..=5 {
            assert!(!n.deve_avisar("s1", Some(seq), NotifyEvent::TurnoConcluido, agora), "seq {seq} não é ao vivo");
        }
        assert!(n.deve_avisar("s1", Some(6), NotifyEvent::TurnoConcluido, agora), "seq 6 é ao vivo");
    }

    #[test]
    fn sessao_sem_snapshot_nunca_avisa() {
        let mut n = Notificador::default();
        assert!(!n.deve_avisar("desconhecida", Some(10), NotifyEvent::PerguntaPendente, Instant::now()));
    }

    #[test]
    fn evento_volatil_sem_seq_nao_avisa() {
        let mut n = Notificador::default();
        n.registra_snapshot("s1", 0);
        assert!(!n.deve_avisar("s1", None, NotifyEvent::PerguntaPendente, Instant::now()));
    }

    #[test]
    fn mesmo_evento_na_mesma_sessao_coalesce_por_um_segundo() {
        let mut n = Notificador::default();
        n.registra_snapshot("s1", 0);
        let t0 = Instant::now();
        assert!(n.deve_avisar("s1", Some(1), NotifyEvent::ErroNaSessao, t0));
        assert!(!n.deve_avisar("s1", Some(2), NotifyEvent::ErroNaSessao, t0 + Duration::from_millis(500)));
        // Exatamente 1 s depois já é outro aviso.
        assert!(n.deve_avisar("s1", Some(3), NotifyEvent::ErroNaSessao, t0 + COALESCENCIA));
    }

    #[test]
    fn coalescencia_separa_evento_e_sessao() {
        let mut n = Notificador::default();
        n.registra_snapshot("s1", 0);
        n.registra_snapshot("s2", 0);
        let t0 = Instant::now();
        assert!(n.deve_avisar("s1", Some(1), NotifyEvent::PerguntaPendente, t0));
        assert!(n.deve_avisar("s1", Some(2), NotifyEvent::PermissaoPendente, t0), "outro evento na mesma sessão");
        assert!(n.deve_avisar("s2", Some(1), NotifyEvent::PerguntaPendente, t0), "mesmo evento em outra sessão");
    }

    #[test]
    fn coalescencia_nao_registra_aviso_bloqueado_pelo_limite() {
        let mut n = Notificador::default();
        n.registra_snapshot("s1", 9);
        let t0 = Instant::now();
        // Replay bloqueado não pode consumir a janela de coalescência do evento ao vivo.
        assert!(!n.deve_avisar("s1", Some(3), NotifyEvent::TurnoConcluido, t0));
        assert!(n.deve_avisar("s1", Some(10), NotifyEvent::TurnoConcluido, t0));
    }
}
