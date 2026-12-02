//! Corpo do painel Git (P11): cabeçalho, barra de lote, estados e lista virtualizada (`ListState`,
//! como o chat). As linhas estão em `git_row`; o rodapé de commit, em `git_commit_footer`.

use crate::text_clip::UmaLinha;
use crate::{
    diff_view,
    git_ops::batch_counts,
    git_rows::{filas, ix_clampado, Fila},
    icons::icon,
    tokens::Palette,
    LunaApp,
};
use gpui::{
    div, list, prelude::*, px, relative, AnyElement, AnyView, App, Context, FocusHandle, ListAlignment, ListOffset, ListState,
    Render, SharedString, Stateful, Window,
};

/// Fonte mono do sistema para branch, letras de status e badges (`tokens.md` §2).
pub const FONTE_MONO: &str = "Consolas";

/// Estado de UI do painel Git que não é modelo: lista virtualizada, foco e menu do commit.
pub struct GitUi {
    pub list: ListState,
    /// Último conteúdo da lista. Serve ao processador de itens e a detectar mudanças (`reset`).
    pub filas: Vec<Fila>,
    /// Foco das seções: Enter ou Espaço recolhem e expandem.
    pub foco_secoes: [FocusHandle; 3],
    /// Menu do botão de commit (Commit, Commit e Push, Commit e Sync) aberto.
    pub menu_commit: bool,
}

impl GitUi {
    pub fn new(cx: &mut App) -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            filas: Vec::new(),
            foco_secoes: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            menu_commit: false,
        }
    }
}

/// Tooltip do painel. O estilo não está na spec: usa os tokens de popover.
pub struct Dica {
    texto: SharedString,
    p: Palette,
}

impl Render for Dica {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(self.p.bg_surface_elevated)
            .border_1()
            .border_color(self.p.border_hover)
            .text_size(px(11.))
            .text_color(self.p.text_primary)
            .child(self.texto.clone())
    }
}

/// Construtor de tooltip para `.tooltip(...)`.
pub fn dica(texto: impl Into<SharedString>, p: Palette) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let texto: SharedString = texto.into();
    move |_, cx| cx.new(|_| Dica { texto: texto.clone(), p }).into()
}

/// Botão de ação do painel (P11, "Ações de linha"): 11 px, fundo `bg-surface`, borda `border-hover`, raio 6 px.
/// Desabilitado: texto e borda em `text-subtle`, sem reação ao cursor.
pub fn acao_btn(id: impl Into<gpui::ElementId>, rotulo: impl Into<SharedString>, p: Palette, ativo: bool) -> Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .flex_none()
        .max_w(px(140.))
        .truncate()
        .px_1p5()
        .py_px()
        .rounded(px(6.))
        .border_1()
        .bg(p.bg_surface)
        .text_size(px(11.))
        .child(rotulo.into());
    if ativo {
        base.border_color(p.border_hover).text_color(p.text_muted).cursor_pointer().hover(move |s| s.text_color(p.text_primary))
    } else {
        // Desabilitado: não reage e não deixa o clique chegar à seção ou à linha (P11).
        base.border_color(p.border_subtle).text_color(p.text_subtle).on_click(|_, _, cx| cx.stop_propagation())
    }
}

/// Texto de um estado do corpo (vazio, erro, carregando).
pub fn texto_estado(texto: &str, p: Palette) -> gpui::Div {
    div().px_3().py_2().text_size(px(12.)).text_color(p.text_subtle).child(texto.to_string())
}

fn esqueleto(p: Palette, frac: f32) -> gpui::Div {
    div().w(relative(frac)).h(px(12.)).rounded(px(4.)).bg(p.bg_surface_elevated)
}

impl LunaApp {
    /// Painel Git inteiro, dentro da coluna direita: cabeçalho, lote, corpo, diff e rodapé de commit.
    pub(crate) fn render_git_panel(&mut self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        self.sincroniza_filas_git();
        let mut col = div().flex_1().min_h_0().flex().flex_col().child(self.render_git_cabecalho(p, cx));
        if !self.git_state.selecao.is_empty() {
            col = col.child(self.render_git_lote(p, cx));
        }
        col = col.child(self.render_git_corpo(p, cx));
        if !self.git_state.diff_lines.is_empty() {
            col = col.child(diff_view::render_diff_lines("git-diff-scroll", &self.git_state.diff_lines, px(180.), p));
        }
        col.child(self.render_git_rodape(p, cx))
    }

    /// Refaz a lista achatada quando ela muda. `reset` só acontece nesse caso: a lista mede os itens.
    fn sincroniza_filas_git(&mut self) {
        let novas = filas(&self.git_state.files, &self.git_state.recolhidas, &self.git_state.confirmacao);
        if novas != self.git_ui.filas {
            // `reset` zera a rolagem: guarda o item do topo e volta a ele, limitado ao novo tamanho.
            let topo = self.git_ui.list.logical_scroll_top();
            self.git_ui.list.reset(novas.len());
            let ix = ix_clampado(topo.item_ix, novas.len());
            let offset_in_item = if ix == topo.item_ix { topo.offset_in_item } else { px(0.) };
            self.git_ui.list.scroll_to(ListOffset { item_ix: ix, offset_in_item });
            self.git_ui.filas = novas;
        }
    }

    fn render_git_cabecalho(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let g = &self.git_state;
        let contador = g.is_repo.then(|| if g.loading { "…".to_string() } else { g.files.len().to_string() });
        div()
            .flex_none()
            .min_h(px(42.))
            .px_3()
            .border_b_1()
            .border_color(p.border_subtle)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .uma_linha()
                    .font_family(FONTE_MONO)
                    .text_size(px(12.))
                    .text_color(p.text_primary)
                    .child(g.branch.clone()),
            )
            .when_some(contador, |d, c| {
                d.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .rounded_full()
                        .bg(p.bg_surface_elevated)
                        .text_size(px(11.))
                        .text_color(p.text_muted)
                        .child(c),
                )
            })
            .child(
                div()
                    .id("git-refresh")
                    .flex_none()
                    .size(px(24.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface_elevated))
                    .tooltip(dica(self.tr("Atualizar", "Refresh"), p))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sync_right_workspace(cx);
                        this.refresh_git(cx);
                        cx.notify();
                    }))
                    .child(icon("icons/refresh.svg", px(13.), p.text_muted)),
            )
    }

    /// Barra de lote (P11): aparece só com seleção. Contagens de `batch_counts`.
    fn render_git_lote(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let (preparar, despreparar) = batch_counts(&self.git_state.selecao.chaves(), &self.git_state.files);
        let n = self.git_state.selecao.len();
        let rotulo_n = format!("{n} {}", self.tr("selecionados", "selected"));
        let livre = self.git_state.pode_alterar_arquivos();
        let (ativo_preparar, ativo_despreparar) = (preparar > 0 && livre, despreparar > 0 && livre);
        let btn_preparar = format!("{} ({preparar})", self.tr("Preparar", "Stage"));
        let btn_despreparar = format!("{} ({despreparar})", self.tr("Despreparar", "Unstage"));
        div()
            .flex_none()
            .px_2p5()
            .py_1p5()
            .bg(p.bg_surface_elevated)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(div().flex_grow().flex_shrink().min_w(px(60.)).uma_linha().text_size(px(11.5)).text_color(p.text_primary).child(rotulo_n))
            .child(
                acao_btn("git-lote-preparar", btn_preparar, p, ativo_preparar).when(ativo_preparar, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.lote_preparar(cx);
                        cx.notify();
                    }))
                }),
            )
            .child(
                acao_btn("git-lote-despreparar", btn_despreparar, p, ativo_despreparar).when(ativo_despreparar, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.lote_despreparar(cx);
                        cx.notify();
                    }))
                }),
            )
            .child(
                div()
                    .id("git-lote-limpar")
                    .flex_none()
                    .px_1p5()
                    .text_size(px(11.))
                    .text_color(p.text_muted)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(p.text_primary))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.git_state.limpa_selecao();
                        cx.notify();
                    }))
                    .child(self.tr("Limpar", "Clear").to_string()),
            )
    }

    /// Corpo: estados (erro, carregando, fora de Git, vazio) ou a lista virtualizada.
    fn render_git_corpo(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let g = &self.git_state;
        if g.error {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(texto_estado(self.tr("Não foi possível ler o Git desta pasta.", "Could not read Git for this folder."), p))
                .child(
                    div().px_3().child(acao_btn("git-tentar", self.tr("Tentar de novo", "Try again").to_string(), p, true).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.refresh_git(cx);
                            cx.notify();
                        }),
                    )),
                )
                .into_any_element();
        }
        if g.loading && !g.carregado {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .child(esqueleto(p, 0.9))
                .child(esqueleto(p, 0.7))
                .child(esqueleto(p, 0.8))
                .child(div().text_size(px(12.)).text_color(p.text_muted).child(self.tr("Carregando alterações...", "Loading changes...").to_string()))
                .into_any_element();
        }
        if !g.is_repo {
            // Fora de repositório o texto fica só no rodapé (P11): o corpo fica vazio.
            return div().flex_1().into_any_element();
        }
        if g.files.is_empty() {
            return div().flex_1().child(texto_estado(self.tr("Nenhuma alteração", "No changes"), p)).into_any_element();
        }
        let itens = cx.processor(move |this: &mut LunaApp, ix: usize, _: &mut Window, cx: &mut Context<LunaApp>| {
            this.render_git_item(ix, p, cx)
        });
        list(self.git_ui.list.clone(), itens).flex_1().min_h_0().into_any_element()
    }

    /// Um item da lista virtualizada.
    fn render_git_item(&self, ix: usize, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        match self.git_ui.filas.get(ix).cloned() {
            Some(Fila::Cabecalho { secao, total }) => self.render_git_secao(secao, total, p, cx),
            Some(Fila::Arquivo(i)) => self.render_git_arquivo(i, p, cx),
            Some(Fila::Aviso(n)) => self.render_git_aviso(n, p),
            None => div().into_any_element(),
        }
    }
}
