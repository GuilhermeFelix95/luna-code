//! Auto scroll do chat: acompanha o fim enquanto o usuário está nele; ao rolar para cima, pausa
//! até ele voltar ao fim. Decisões puras, testáveis, sobre o `ListState` do gpui 0.2.2.

use gpui::{ListOffset, ListScrollEvent, ListState, px};
use std::ops::Range;

/// Estado do auto scroll. `seguindo = true` significa que o chat acompanha o fim.
pub struct SeguirFim {
    seguindo: bool,
}

impl SeguirFim {
    pub fn new() -> Self {
        Self { seguindo: true }
    }

    /// Evento de rolagem do usuário (roda do mouse ou trackpad).
    pub fn ao_rolar(&mut self, ev: &ListScrollEvent) {
        self.seguindo = esta_no_fim(ev);
    }

    /// Lista reposicionada no fim (troca de sessão, envio do usuário, abertura).
    pub fn ao_reposicionar(&mut self) {
        self.seguindo = true;
    }

    /// Após item novo ou delta de texto: a lista deve ser ancorada no fim?
    pub fn deve_ancorar(&self, itens: usize) -> bool {
        self.seguindo && itens > 0
    }
}

/// `true` quando a posição da lista está no fim.
/// Usa `is_scrolled` (gpui: `logical_scroll_top` é `None` só no fim). `visible_range` não serve:
/// ao subir um pouco, o último item continua visível parcialmente.
pub fn esta_no_fim(ev: &ListScrollEvent) -> bool {
    !ev.is_scrolled
}

/// Ancora a lista no fim. `item_ix == item_count` com offset 0 é o mesmo estado que o gpui usa
/// por padrão em `ListAlignment::Bottom`: o layout o converte em "fixo no fim", que acompanha
/// itens e deltas que crescem depois.
pub fn ancorar_no_fim(list: &ListState) {
    list.scroll_to(ListOffset {
        item_ix: list.item_count(),
        offset_in_item: px(0.),
    });
}

/// Faixa de linhas a anexar à lista quando a sessão passa de `atual` para `total` itens.
/// Só trata crescimento: a lista só encolhe com `reset` (troca de sessão).
pub fn plano_de_insercao(atual: usize, total: usize) -> Option<Range<usize>> {
    (total > atual).then_some(atual..total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ListAlignment, ListScrollEvent};

    fn evento(visible: std::ops::Range<usize>, count: usize, is_scrolled: bool) -> ListScrollEvent {
        ListScrollEvent { visible_range: visible, count, is_scrolled }
    }

    #[test]
    fn comeca_acompanhando_o_fim() {
        let s = SeguirFim::new();
        assert!(s.deve_ancorar(3));
        assert!(!s.deve_ancorar(0));
    }

    #[test]
    fn rolar_para_cima_pausa_e_itens_novos_nao_forcam_scroll() {
        let mut s = SeguirFim::new();
        s.ao_rolar(&evento(0..2, 5, true));
        assert!(!s.deve_ancorar(6));
        assert!(!s.deve_ancorar(7));
    }

    #[test]
    fn esta_no_fim_usa_is_scrolled_e_nao_o_range_visivel() {
        // Último item ainda visível ao subir um pouco: conta como fora do fim.
        assert!(!esta_no_fim(&evento(2..4, 4, true)));
        // Último item visível sem rolagem: está no fim.
        assert!(esta_no_fim(&evento(2..4, 4, false)));
    }

    #[test]
    fn voltar_ao_fim_retoma_o_acompanhamento() {
        let mut s = SeguirFim::new();
        s.ao_rolar(&evento(0..2, 5, true));
        s.ao_rolar(&evento(3..5, 5, false));
        assert!(s.deve_ancorar(5));
    }

    #[test]
    fn reposicionar_no_fim_retoma_mesmo_pausado() {
        let mut s = SeguirFim::new();
        s.ao_rolar(&evento(0..2, 5, true));
        s.ao_reposicionar();
        assert!(s.deve_ancorar(5));
    }

    #[test]
    fn ancorar_leva_a_lista_do_topo_para_o_fim() {
        let list = ListState::new(3, ListAlignment::Bottom, px(400.));
        list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        assert_eq!(list.logical_scroll_top().item_ix, 0);
        ancorar_no_fim(&list);
        assert_eq!(list.logical_scroll_top().item_ix, 3);
    }

    #[test]
    fn lista_no_fim_segue_itens_acrescentados() {
        let list = ListState::new(3, ListAlignment::Bottom, px(400.));
        ancorar_no_fim(&list);
        list.splice(3..3, 2);
        assert_eq!(list.logical_scroll_top().item_ix, 5);
    }

    #[test]
    fn plano_anexa_so_o_que_cresceu() {
        assert_eq!(plano_de_insercao(3, 5), Some(3..5));
        assert_eq!(plano_de_insercao(0, 1), Some(0..1));
        assert_eq!(plano_de_insercao(5, 5), None);
        assert_eq!(plano_de_insercao(5, 3), None);
    }
}
