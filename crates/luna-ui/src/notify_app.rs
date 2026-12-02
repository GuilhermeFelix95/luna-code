//! Ligação das notificações (P13) ao app: snapshots, eventos ao vivo e o botão Testar.
//! A decisão e os textos estão em `notify`; aqui só se lê o estado da UI.

use crate::{bridge::BridgeMsg, icons::cli_display_name, notify, LunaApp};
use luna_protocol::Event;
use std::time::Instant;

impl LunaApp {
    /// Registra o `last_seq` de cada sessão que a UI recebe por snapshot (critério anti-replay em `notify`).
    /// Chamado antes de aplicar a mensagem: o replay do histórico chega depois do snapshot.
    pub(crate) fn registra_snapshots(&mut self, msg: &BridgeMsg) {
        match msg {
            BridgeMsg::Connected { sessions, .. } | BridgeMsg::WorkspaceOpened { sessions, .. } => {
                for s in sessions {
                    self.notificador.registra_snapshot(&s.session_id, s.last_seq);
                }
            }
            BridgeMsg::SessionCreated { session } | BridgeMsg::SessionResumedNative { session } => {
                self.notificador.registra_snapshot(&session.session_id, session.last_seq);
            }
            BridgeMsg::SessionResumedPlanB { new_session, .. } => {
                self.notificador.registra_snapshot(&new_session.session_id, new_session.last_seq);
            }
            _ => {}
        }
    }

    /// Avisa um evento ao vivo que notifica (P13). Chamado antes de aplicar o evento na sessão.
    pub(crate) fn avisa_se_novo(&mut self, sessao: &str, seq: Option<u64>, event: &Event) {
        let Some(evento) = notify::evento_de(event) else {
            return;
        };
        let acao = notify::decide(self.prefs.notify_toast, self.prefs.notify_sound);
        if acao == notify::Acao::Nada {
            return;
        }
        let linha2 = {
            let st = self.state.borrow();
            let Some(s) = st.sessions.get(sessao) else {
                return;
            };
            notify::linha2(cli_display_name(&s.info.cli), &s.info.cwd)
        };
        if !self.notificador.deve_avisar(sessao, seq, evento, Instant::now()) {
            return;
        }
        notify::dispara(acao, notify::titulo(evento, self.prefs.lang), &linha2);
    }

    /// Botão Testar: dispara o evento escolhido respeitando as chaves atuais e guarda o resultado.
    pub(crate) fn testa_notificacao(&mut self) {
        let acao = notify::decide(self.prefs.notify_toast, self.prefs.notify_sound);
        let titulo = notify::titulo(self.teste_evento, self.prefs.lang);
        let linha2 = self.linha2_da_sessao_selecionada().unwrap_or_default();
        notify::dispara(acao, titulo, &linha2);
        self.teste_resultado = notify::resultado_do_teste(acao, self.prefs.lang);
    }

    /// Linha 2 do teste: a CLI e a pasta da sessão selecionada. Sem sessão, a linha 2 fica vazia.
    fn linha2_da_sessao_selecionada(&self) -> Option<String> {
        let st = self.state.borrow();
        let sid = st.selected_session_id()?;
        let s = st.sessions.get(sid)?;
        Some(notify::linha2(cli_display_name(&s.info.cli), &s.info.cwd))
    }
}
