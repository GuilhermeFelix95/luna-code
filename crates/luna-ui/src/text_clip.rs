//! Texto de uma linha com reticências (`…`) dentro de contêineres flex.
//!
//! Por que não basta `.truncate()` (gpui 0.2.2): `truncate` liga `Nowrap`. Com `Nowrap`,
//! `wrap_width` é `None` e o cache de `TextLayout` (`gpui/src/elements/text.rs`, ~373-378)
//! devolve o tamanho da primeira medição para toda medição seguinte. Um filho de flex com
//! base `auto` é medido primeiro com largura máxima (`taffy/src/compute/flexbox.rs`, ~743-761),
//! sem limite, então o texto inteiro fica no cache. Depois ele é pintado inteiro e só o
//! `overflow_hidden` corta, sem `…`.
//!
//! Com `Normal`, a medição com largura definida recalcula (o `wrap_width` muda) e aplica
//! `truncate_line` (`text_overflow`), e `line_clamp(1)` limita a uma linha.
//!
//! Regras de uso:
//! - O elemento que recebe o helper é o que contém o texto (o texto é o único filho dele).
//! - Ele vira `block`: um filho de flex com `min-width: auto` é medido em min-content, que
//!   vem do cache (largura cheia) e impede o encolhimento. Num bloco isso não acontece.
//! - A largura continua vindo do contêiner: o chamador mantém `flex_1`, `min_w_0` e `max_w`.

use gpui::Styled;

/// Aplica "uma linha com reticências" ao elemento que contém o texto.
pub fn uma_linha<E: Styled>(el: E) -> E {
    el.block().whitespace_normal().line_clamp(1).text_ellipsis()
}

/// Forma encadeável de [`uma_linha`]: `div().min_w_0().uma_linha().child(texto)`.
pub trait UmaLinha: Styled + Sized {
    fn uma_linha(self) -> Self {
        uma_linha(self)
    }
}

impl<E: Styled> UmaLinha for E {}

#[cfg(test)]
mod tests {
    use super::{uma_linha, UmaLinha};
    use gpui::{div, Display, Overflow, Styled, TextOverflow, WhiteSpace};

    /// Regressão: o helper precisa usar `Normal` (não `Nowrap`), limitar a 1 linha, pôr `…`
    /// e virar bloco. Sem isso, a medição fica em cache e o texto é cortado sem reticências.
    #[test]
    fn uma_linha_usa_bloco_quebra_normal_uma_linha_e_reticencias() {
        let mut el = uma_linha(div());

        assert_eq!(el.style().display, Some(Display::Block));
        let ts = el.text_style().as_ref().expect("estilo de texto definido");
        assert_eq!(ts.white_space, Some(WhiteSpace::Normal));
        assert_eq!(ts.line_clamp, Some(1));
        assert_eq!(ts.text_overflow, Some(TextOverflow::Truncate("…".into())));
        assert_eq!(el.style().overflow.x, Some(Overflow::Hidden));
    }

    /// O helper não pode decidir a largura: `flex_1`/`min_w_0` do chamador continuam no elemento.
    #[test]
    fn uma_linha_preserva_estilos_de_largura_do_chamador() {
        let mut el = uma_linha(div().flex_1().min_w_0());

        assert_eq!(el.style().flex_grow, Some(1.0));
        assert!(el.style().min_size.width.is_some());
    }

    /// A forma encadeável equivale à função: mesmos estilos.
    #[test]
    fn forma_encadeavel_aplica_os_mesmos_estilos() {
        let mut el = div().uma_linha();
        assert_eq!(el.style().display, Some(Display::Block));
        let ts = el.text_style().as_ref().expect("estilo de texto definido");
        assert_eq!(ts.line_clamp, Some(1));
        assert_eq!(ts.white_space, Some(WhiteSpace::Normal));
    }
}
