//! Rodapé de commit do painel Git (P11), fixo fora da rolagem: caixa de mensagem, botão dividido
//! (Commit + menu) e a linha de motivo ou de retorno.

use crate::text_clip::UmaLinha;
use crate::{
    git_actions::ModoCommit,
    git_panel::MotivoCommit,
    git_view::dica,
    tokens::{sombra_popover, Palette},
    LunaApp,
};
use gpui::{div, prelude::*, px, FontWeight, Stateful};

impl LunaApp {
    pub(crate) fn render_git_rodape(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mensagem = self.git_commit_input.read(cx).text();
        let motivo = self.git_state.motivo_commit(&mensagem);
        let habilitado = motivo.habilitado();
        let texto_motivo = self.texto_motivo(motivo);
        // Sem motivo para desabilitar, a linha mostra o retorno da última ação (P11).
        let linha = if habilitado { self.git_state.feedback.clone().unwrap_or_default() } else { texto_motivo.clone().unwrap_or_default() };

        let mut rodape = div()
            .flex_none()
            .border_t_1()
            .border_color(p.border_subtle)
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex_none()
                    .rounded(px(6.))
                    .bg(p.bg_code_block)
                    .px_3()
                    .py_px()
                    .min_h(px(30.))
                    .child(self.git_commit_input.clone()),
            );
        if self.git_ui.menu_commit && habilitado {
            rodape = rodape.child(self.render_menu_commit(p, cx));
        }
        rodape
            .child(self.render_commit_botoes(p, habilitado, texto_motivo, cx))
            .child(
                div()
                    .min_h(px(14.))
                    .text_size(px(11.))
                    .text_color(p.text_subtle)
                    .uma_linha()
                    .child(linha),
            )
    }

    /// Motivo do Commit desabilitado (P11). `None` quando não há texto (carregando, erro, operação).
    fn texto_motivo(&self, motivo: MotivoCommit) -> Option<String> {
        let texto = match motivo {
            MotivoCommit::NaoRepo => self.tr("Esta pasta não é um repositório Git.", "This folder is not a Git repository."),
            MotivoCommit::Conflitos => self.tr("Resolva os conflitos antes de commitar", "Resolve conflicts before committing"),
            MotivoCommit::SemPreparados => self.tr("Prepare ao menos um arquivo", "Stage at least one file"),
            MotivoCommit::SemMensagem => self.tr("Escreva a mensagem do commit", "Write the commit message"),
            MotivoCommit::Habilitado | MotivoCommit::Silencioso => return None,
        };
        Some(texto.to_string())
    }

    /// Fecha o menu do commit (clique fora ou Esc). `true` se estava aberto.
    pub(crate) fn fecha_menu_commit(&mut self) -> bool {
        std::mem::replace(&mut self.git_ui.menu_commit, false)
    }

    /// Botão dividido: `Commit` (30 px, largura fixa pelo espaço) e a seta de 30 px que abre o menu.
    fn render_commit_botoes(&self, p: Palette, habilitado: bool, motivo: Option<String>, cx: &mut Context<Self>) -> gpui::Div {
        let (fundo, texto) = if habilitado { (p.text_primary, p.text_primary_fg) } else { (p.bg_surface_elevated, p.text_subtle) };
        let mut commit = div()
            .id("git-commit")
            .flex_1()
            .h(px(30.))
            .rounded_l(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .bg(fundo)
            .text_color(texto)
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.tr("Commit", "Commit").to_string());
        let mut seta = div()
            .id("git-commit-menu")
            .flex_none()
            .w(px(30.))
            .h(px(30.))
            .rounded_r(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(p.bg_surface)
            .bg(fundo)
            .text_color(texto)
            .text_size(px(10.))
            .child("▾")
            .tooltip(dica(self.tr("Mais opções de commit", "More commit options"), p));
        if habilitado {
            commit = commit.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                this.commit_op(cx, ModoCommit::Commit);
                cx.notify();
            }));
            // Para a propagação: o clique na seta não pode cair no fechamento "clique fora" da raiz.
            seta = seta.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.git_ui.menu_commit = !this.git_ui.menu_commit;
                cx.notify();
            }));
        } else if let Some(motivo) = motivo {
            // Tooltip do botão desabilitado: o mesmo motivo da linha (P11).
            commit = commit.tooltip(dica(motivo, p));
        }
        div().w_full().flex().items_center().child(commit).child(seta)
    }

    /// Menu do commit, aberto acima da linha de commit: largura do rodapé menos 20 px (P11).
    fn render_menu_commit(&self, p: Palette, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let itens = [
            (ModoCommit::Commit, self.tr("Commit", "Commit")),
            (ModoCommit::Push, self.tr("Commit e Push", "Commit and Push")),
            (ModoCommit::Sync, self.tr("Commit e Sync", "Commit and Sync")),
        ];
        let mut menu = div()
            .id("git-commit-menu-lista")
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .mx(px(2.))
            .p_1()
            .rounded(px(8.))
            .bg(p.bg_surface_elevated)
            .border_1()
            .border_color(p.border_hover)
            .shadow(vec![sombra_popover()])
            .flex()
            .flex_col();
        for (idx, (modo, rotulo)) in itens.into_iter().enumerate() {
            menu = menu.child(
                div()
                    .id(("git-menu-item", idx))
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(p.text_primary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_op(cx, modo);
                        cx.notify();
                    }))
                    .child(rotulo.to_string()),
            );
        }
        menu
    }
}
