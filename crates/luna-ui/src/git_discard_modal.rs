//! Modal de confirmação de descarte do painel Git (P11, G2.25). Aparece quando há um alvo armado.

use crate::{
    btn_ghost,
    git_discard_copy::{texto_descarte, Caixa},
    git_selection::arquivos_do_alvo,
    git_view::FONTE_MONO,
    prefs::Lang,
    tokens::Palette,
    LunaApp,
};
use gpui::{div, prelude::*, px, Context, FontWeight, KeyDownEvent};

impl LunaApp {
    /// Modal de descarte, se houver alvo armado. Cobre a janela com o fundo escurecido.
    pub(crate) fn render_modal_descarte_git(&self, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let alvo = self.git_state.confirmacao.alvo()?.clone();
        let arquivos = arquivos_do_alvo(&self.git_state.files, &alvo);
        let texto = texto_descarte(&alvo, &arquivos, matches!(self.prefs.lang, Lang::En));
        let caixa = match texto.caixa {
            Caixa::Contagem(c) => div().text_color(p.text_muted).child(c),
            // Caminho longo quebra em várias linhas e nunca decide a largura (tokens.md §3).
            Caixa::Caminho(c) => div().font_family(FONTE_MONO).text_size(px(11.5)).text_color(p.text_primary).child(c),
        };
        let card = div()
            .w(px(380.))
            .max_w_full()
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_hover)
            .rounded(px(12.))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "enter" {
                    this.confirma_descarte_git(cx);
                }
            }))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(p.text_primary).child(texto.titulo))
            .child(div().text_xs().text_color(p.text_muted).child(texto.descricao))
            .child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface_elevated)
                    .text_xs()
                    .child(caixa),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(btn_ghost("git-descarte-cancelar", self.tr("Cancelar", "Cancel"), false, p).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.git_state.confirmacao.cancela();
                            cx.notify();
                        },
                    )))
                    .child(
                        btn_ghost("git-descarte-confirmar", &texto.confirmar, true, p)
                            .text_color(p.status_error)
                            .border_color(p.error_border)
                            .on_click(cx.listener(|this, _, _, cx| this.confirma_descarte_git(cx))),
                    ),
            );
        // Clicar no fundo escurecido cancela; o card não repassa o clique.
        Some(
            div()
                .id("git-descarte-backdrop")
                .absolute()
                .inset_0()
                .bg(p.modal_backdrop)
                .flex()
                .items_center()
                .justify_center()
                .px_4()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.git_state.confirmacao.cancela();
                    cx.notify();
                }))
                .child(div().id("git-descarte-card").on_click(|_, _, cx| cx.stop_propagation()).child(card)),
        )
    }

    /// Confirma o descarte pendente (botão ou Enter). Sem alvo armado, não faz nada.
    pub(crate) fn confirma_descarte_git(&mut self, cx: &mut Context<Self>) {
        if let Some(alvo) = self.git_state.confirmacao.confirma() {
            self.descarta_alvo(&alvo, cx);
        }
        cx.notify();
    }
}
