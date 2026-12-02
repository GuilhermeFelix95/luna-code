//! Linhas do painel Git (P11): cabeçalho de seção (30 px) e linha de arquivo (28 px), com seleção,
//! badge, nome e pasta, letra de status e a camada de ações que aparece no hover.

use crate::text_clip::UmaLinha;
use crate::{
    git_ops::GitFile,
    git_rows::{badge_extensao, caminhos_da_secao, letra_status, nome_e_pasta, secao_de, tooltip_status, Secao},
    git_selection::Alvo,
    git_view::{acao_btn, dica, FONTE_MONO},
    icons::icon,
    tokens::Palette,
    LunaApp,
};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, hsla, AnyElement, ClickEvent, FontWeight, Hsla,
    KeyDownEvent, Stateful,
};

/// Cor da letra de status (P11): M working, A idle, D error, C permission, U subtle; R e demais muted.
fn cor_status(p: Palette, letra: &str) -> Hsla {
    match letra {
        "M" => p.status_working,
        "A" => p.status_idle,
        "D" => p.status_error,
        "C" => p.status_permission,
        "U" => p.text_subtle,
        _ => p.text_muted,
    }
}

impl LunaApp {
    /// Cabeçalho de seção: seta, título, contador e ações. Clique, Enter ou Espaço recolhe e expande.
    pub(crate) fn render_git_secao(&self, secao: Secao, total: usize, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let idx = Secao::ORDEM.iter().position(|s| *s == secao).unwrap_or(0);
        let recolhida = self.git_state.recolhidas.esta(secao);
        let (titulo_pt, titulo_en) = match secao {
            Secao::Preparadas => ("Preparadas", "Staged"),
            Secao::Alteracoes => ("Alterações", "Changes"),
            Secao::Conflitos => ("Conflitos", "Conflicts"),
        };
        // Ações da seção ficam inativas sem linhas e enquanto commit/push/sync roda.
        let ativo = total > 0 && self.git_state.pode_alterar_arquivos();
        let mut acoes = div().flex_none().flex().items_center().gap_1();
        match secao {
            Secao::Preparadas => {
                acoes = acoes.child(
                    acao_btn("git-sec-despreparar", self.tr("Despreparar todos", "Unstage all"), p, ativo).when(ativo, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let caminhos = caminhos_da_secao(&this.git_state.files, Secao::Preparadas);
                            this.despreparar_caminhos(caminhos, cx);
                            cx.notify();
                        }))
                    }),
                );
            }
            Secao::Alteracoes => {
                acoes = acoes.child(
                    acao_btn("git-sec-preparar", self.tr("Preparar todos", "Stage all"), p, ativo).when(ativo, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let caminhos = caminhos_da_secao(&this.git_state.files, Secao::Alteracoes);
                            this.prepara_caminhos(caminhos, cx);
                            cx.notify();
                        }))
                    }),
                );
                acoes = acoes.child(self.botao_descartar_tudo(p, ativo, cx));
            }
            Secao::Conflitos => {}
        }
        let foco = self.git_ui.foco_secoes[idx].clone();
        div()
            .id(("git-secao", idx))
            .track_focus(&foco)
            .tab_stop(true)
            .h(px(30.))
            .px_2p5()
            .flex()
            .items_center()
            .gap_1p5()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.git_state.recolhidas.alterna(secao);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                    this.git_state.recolhidas.alterna(secao);
                    cx.notify();
                }
            }))
            .child(div().w(px(10.)).text_size(px(10.)).text_color(p.text_muted).child(if recolhida { "▸" } else { "▾" }))
            .child(
                div()
                    .flex_shrink()
                    .min_w_0()
                    .uma_linha()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(self.tr(titulo_pt, titulo_en).to_string()),
            )
            .child(div().flex_none().text_size(px(12.)).text_color(p.text_muted).child(total.to_string()))
            .child(div().flex_1())
            .child(acoes)
            .into_any_element()
    }

    /// `Descartar tudo` (ícone de lixeira). Abre o modal de confirmação (G2.25).
    fn botao_descartar_tudo(&self, p: Palette, ativo: bool, cx: &mut Context<Self>) -> AnyElement {
        let clique = cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            if !this.git_state.pode_alterar_arquivos() {
                return;
            }
            this.git_state.confirmacao.arma(Alvo::Tudo);
            window.focus(&this.focus);
            cx.notify();
        });
        let mut btn = div()
            .id("git-sec-descartar")
            .flex_none()
            .size(px(20.))
            .rounded(px(6.))
            .border_1()
            .border_color(if ativo { p.border_hover } else { p.border_subtle })
            .bg(p.bg_surface)
            .flex()
            .items_center()
            .justify_center()
            .child(icon("icons/trash.svg", px(11.), if ativo { p.text_muted } else { p.text_subtle }))
            .tooltip(dica(self.tr("Descartar tudo", "Discard all"), p));
        if ativo {
            btn = btn.cursor_pointer().on_click(clique);
        } else {
            // Desabilitado: não recolhe a seção (P11).
            btn = btn.on_click(|_, _, cx| cx.stop_propagation());
        }
        btn.into_any_element()
    }

    /// Linha de arquivo (28 px).
    pub(crate) fn render_git_arquivo(&self, i: usize, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = self.git_state.files.get(i).cloned() else { return div().into_any_element() };
        let selecionada = self.git_state.selecao.contem(&f.path, f.staged);
        let (nome, pasta) = nome_e_pasta(&f.path);
        let (nome, pasta) = (nome.to_string(), pasta.to_string());
        let letra = letra_status(&f.code).to_string();

        let linha = div()
            .id(("git-file", i))
            .group("git-row")
            .relative()
            .h(px(28.))
            .w_full()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .when(selecionada, |d| d.bg(p.bg_selection))
            .when(!selecionada, |d| d.hover(move |s| s.bg(p.bg_surface)))
            .on_click(cx.listener({
                let caminho = f.path.clone();
                move |this, ev: &ClickEvent, _, cx| {
                    // Ctrl (Cmd no macOS) + clique alterna a seleção; clique simples mostra o diff.
                    if ev.modifiers().secondary() {
                        this.git_state.alterna_selecao(&caminho, f.staged);
                        cx.notify();
                    } else {
                        this.select_git_file(&caminho, f.staged, cx);
                    }
                }
            }))
            .child(self.render_checkbox(i, &f, selecionada, p, cx))
            .child(
                div()
                    .flex_none()
                    .w(px(20.))
                    .h(px(15.))
                    .rounded(px(3.))
                    .bg(p.bg_surface_elevated)
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONTE_MONO)
                    .text_size(px(11.))
                    .text_color(p.text_muted)
                    .child(badge_extensao(&nome)),
            )
            .child(
                div()
                    .id(("git-nome", i))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap_1p5()
                    .overflow_hidden()
                    .tooltip(dica(f.path.clone(), p))
                    // O nome tem prioridade; a pasta é que trunca.
                    .child(
                        div()
                            .flex_none()
                            .max_w_full()
                            .uma_linha()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(nome),
                    )
                    .child(div().flex_1().min_w_0().uma_linha().text_size(px(11.)).text_color(p.text_subtle).child(pasta)),
            )
            .child(self.render_letra_status(i, &letra, p))
            .when_some(self.overlay_arquivo(i, &f, p, cx), |d, over| d.child(over));
        linha.into_any_element()
    }

    /// Checkbox de 13 px: aparece no hover da linha e fica visível enquanto a linha está selecionada.
    fn render_checkbox(&self, i: usize, f: &GitFile, selecionada: bool, p: Palette, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let caminho = f.path.clone();
        let staged = f.staged;
        let com_selecao = !self.git_state.selecao.is_empty();
        let mut caixa = div()
            .id(("git-check", i))
            .flex_none()
            .size(px(13.))
            .rounded(px(3.))
            .border_1()
            .border_color(p.border_hover)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.git_state.alterna_selecao(&caminho, staged);
                cx.notify();
            }));
        // Com seleção ativa, o checkbox aparece em todas as linhas (P11).
        if selecionada {
            caixa = caixa.bg(p.text_primary).border_color(p.text_primary).text_color(p.text_primary_fg).child("✓");
        } else if !com_selecao {
            caixa = caixa.invisible().group_hover("git-row", |s| s.visible());
        }
        caixa
    }

    /// Letra de status na cor do status, com tooltip (P11).
    fn render_letra_status(&self, i: usize, letra: &str, p: Palette) -> Stateful<gpui::Div> {
        let base = div()
            .id(("git-status", i))
            .flex_none()
            .font_family(FONTE_MONO)
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cor_status(p, letra))
            .child(letra.to_string());
        match tooltip_status(letra) {
            Some((pt, en)) => base.tooltip(dica(self.tr(pt, en).to_string(), p)),
            None => base,
        }
    }

    /// Ações da linha (camada à direita, 22 px da borda). Só aparece no hover da linha.
    fn overlay_arquivo(&self, i: usize, f: &GitFile, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let caminho = f.path.clone();
        let livre = self.git_state.pode_alterar_arquivos();
        let botoes: Vec<AnyElement> = match secao_de(f) {
            Secao::Preparadas => {
                vec![acao_btn(("git-desp", i), self.tr("Despreparar", "Unstage"), p, livre)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.despreparar_caminhos(vec![caminho.clone()], cx);
                        cx.notify();
                    }))
                    .into_any_element()]
            }
            Secao::Alteracoes => {
                let alvo = Alvo::Arquivo { path: caminho.clone(), staged: false };
                let preparar = acao_btn(("git-prep", i), self.tr("Preparar", "Stage"), p, livre).on_click(cx.listener({
                    let caminho = caminho.clone();
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.prepara_caminhos(vec![caminho.clone()], cx);
                        cx.notify();
                    }
                }));
                let descartar = acao_btn(("git-desc", i), self.tr("Descartar", "Discard"), p, livre).on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        if !this.git_state.pode_alterar_arquivos() {
                            return;
                        }
                        this.git_state.confirmacao.arma(alvo.clone());
                        window.focus(&this.focus);
                        cx.notify();
                    },
                ));
                vec![preparar.into_any_element(), descartar.into_any_element()]
            }
            // Conflito: nenhuma ação por arquivo (P11).
            Secao::Conflitos => return None,
        };
        let fundo = linear_gradient(
            90.,
            linear_color_stop(hsla(0., 0., 0., 0.), 0.),
            linear_color_stop(p.bg_surface_elevated, 0.35),
        );
        let mut camada = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right(px(22.))
            .pl(px(28.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .overflow_hidden()
            .bg(fundo)
            .invisible()
            .group_hover("git-row", |s| s.visible());
        for b in botoes {
            camada = camada.child(b);
        }
        Some(camada)
    }
}
