//! Menu «/» (P9) e card de comando no composer (P10, parte Composer). A regra está em `slash_menu`;
//! aqui ficam o desenho, os cliques e a ponte com o campo (`TextInput`), que entrega as teclas de navegação.

use crate::{
    git_view::{dica, FONTE_MONO},
    icons::icon,
    slash_menu::{self, filtro, Grupo, Secao},
    text_clip::uma_linha,
    text_input::NavKey,
    tokens::{sombra_popover, Palette},
    LunaApp,
};
use gpui::{
    div, prelude::*, px, relative, transparent_black, App, Context, Div, Focusable, Stateful,
};
use luna_protocol::CommandInfo;

impl LunaApp {
    /// Menu visível: sessão ativa, texto que começa com `/` e sem Esc desde a última edição.
    pub(crate) fn slash_visivel(&self, texto: &str) -> bool {
        self.composer_enabled() && slash_menu::menu_aberto(texto) && !self.slash.fechado
    }

    /// Avisa o campo: menu aberto (as teclas de navegação viram `NavEvent`) e card (Enter envia sem texto).
    pub(crate) fn sincroniza_slash(&self, cx: &mut App) {
        let aberto = self.slash_visivel(&self.composer.read(cx).text());
        let card = self.slash.card.is_some();
        self.composer.update(cx, |t, _| {
            t.set_menu_aberto(aberto);
            t.set_envia_vazio(card);
        });
    }

    /// Seções do menu para o filtro do texto, da sessão selecionada.
    fn slash_secoes(&self, texto: &str) -> Vec<Secao> {
        self.state
            .borrow()
            .selected()
            .map(|s| {
                let visiveis = slash_menu::comandos_visiveis(&s.commands);
                slash_menu::secoes(&visiveis, filtro(texto))
            })
            .unwrap_or_default()
    }

    /// Nome do comando no item de posição `ativo` (na ordem exibida).
    fn slash_nome_em(&self, texto: &str, ativo: usize) -> Option<String> {
        let st = self.state.borrow();
        let s = st.selected()?;
        let visiveis = slash_menu::comandos_visiveis(&s.commands);
        let secoes = slash_menu::secoes(&visiveis, filtro(texto));
        let idx = slash_menu::comando_no_indice(&secoes, ativo)?;
        Some(visiveis[idx].name.clone())
    }

    /// Teclas do menu aberto, entregues pelo campo: ↑ e ↓ mudam o ativo; Enter e Tab escolhem.
    pub(crate) fn nav_slash(&mut self, tecla: NavKey, cx: &mut Context<Self>) {
        let texto = self.composer.read(cx).text();
        if !self.slash_visivel(&texto) {
            self.sincroniza_slash(cx);
            return;
        }
        let secoes = self.slash_secoes(&texto);
        let total = slash_menu::total_de_itens(&secoes);
        match tecla {
            NavKey::Up => self.slash.move_ativo(-1, total),
            NavKey::Down => self.slash.move_ativo(1, total),
            NavKey::Confirm => {
                if let Some(nome) = self.slash_nome_em(&texto, self.slash.ativo_em(total)) {
                    self.escolhe_card(nome, cx);
                }
                return;
            }
        }
        if let Some(linha) = slash_menu::linha_do_ativo(&secoes, self.slash.ativo_em(total)) {
            self.slash_scroll.scroll_to_item(linha);
        }
        cx.notify();
    }

    /// Clique em um item: escolhe e devolve o foco ao campo.
    fn escolhe_slash_no_indice(
        &mut self,
        ativo: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let foco = self.composer.read(cx).focus_handle(cx);
        window.focus(&foco);
        let texto = self.composer.read(cx).text();
        if let Some(nome) = self.slash_nome_em(&texto, ativo) {
            self.escolhe_card(nome, cx);
        }
    }

    /// Escolher um item cria o card (substitui o atual) e tira o `/...` do campo (P10).
    fn escolhe_card(&mut self, nome: String, cx: &mut Context<Self>) {
        self.slash.card = Some(nome);
        self.composer.update(cx, |t, cx| t.set_text("", cx));
        self.sincroniza_slash(cx);
        cx.notify();
    }

    /// X do card: remove o comando; o campo volta a ser texto normal.
    fn remove_card(&mut self, cx: &mut Context<Self>) {
        self.slash.card = None;
        self.sincroniza_slash(cx);
        cx.notify();
    }

    /// Esc fecha o menu aberto. Devolve `true` se havia menu para fechar.
    pub(crate) fn fecha_menu_slash(&mut self, cx: &mut Context<Self>) -> bool {
        let texto = self.composer.read(cx).text();
        if !self.slash_visivel(&texto) {
            return false;
        }
        self.slash.fecha();
        self.sincroniza_slash(cx);
        true
    }

    /// Menu acima do composer, com a largura dele. O pai o posiciona de forma absoluta.
    pub(crate) fn render_slash_menu(&self, texto: &str, p: Palette, cx: &mut Context<Self>) -> Div {
        let st = self.state.borrow();
        let Some(s) = st.selected() else {
            return div();
        };
        let mut all_commands = s.commands.clone();
        for plugin in &self.plugins {
            if !plugin.enabled || !plugin.compatible {
                continue;
            }
            for cmd in &plugin.commands {
                let clean = cmd.name.trim_start_matches('/').to_string();
                if !all_commands.iter().any(|c| c.name == clean) {
                    all_commands.push(luna_protocol::CommandInfo {
                        name: clean,
                        description: if cmd.description.is_empty() {
                            format!("Plugin {}", plugin.name)
                        } else {
                            cmd.description.clone()
                        },
                        hint: None,
                        source: luna_protocol::CommandSource::Global,
                    });
                }
            }
        }
        let visiveis = slash_menu::comandos_visiveis(&all_commands);
        let secoes = slash_menu::secoes(&visiveis, filtro(texto));
        let total = slash_menu::total_de_itens(&secoes);
        let ativo = self.slash.ativo_em(total);

        let mut lista = div()
            .id("slash-lista")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.slash_scroll);
        if !s.commands_recebidos {
            lista = lista.child(self.slash_carregando(p));
        } else if total == 0 {
            lista = lista.child(
                div()
                    .px_2()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child(self.tr("Nenhum comando encontrado", "No commands found")),
            );
        } else {
            let mut flat = 0;
            for secao in &secoes {
                lista = lista.child(
                    div()
                        .px_2()
                        .pt_1p5()
                        .pb_0p5()
                        .text_size(px(11.))
                        .text_color(p.text_subtle)
                        .child(self.rotulo_grupo(secao.grupo)),
                );
                for &idx in &secao.itens {
                    lista = lista.child(self.item_slash(
                        flat,
                        &visiveis[idx],
                        secao.grupo,
                        flat == ativo,
                        p,
                        cx,
                    ));
                    flat += 1;
                }
            }
        }

        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(relative(1.))
            .mb(px(6.))
            .max_h(px(260.))
            .p_1()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(p.bg_surface_elevated)
            .border_1()
            .border_color(p.border_hover)
            .shadow(vec![sombra_popover()])
            .occlude()
            .child(lista)
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .text_size(px(11.))
                    .text_color(p.text_subtle)
                    .child(self.tr(
                        "↑ ↓ navegar · Enter escolher · Esc fechar",
                        "↑ ↓ navigate · Enter choose · Esc close",
                    )),
            )
    }

    /// Estado "Carregando": a sessão ainda não recebeu nenhuma lista de comandos.
    fn slash_carregando(&self, p: Palette) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_2()
            .child(
                div()
                    .flex_none()
                    .size(px(10.))
                    .rounded(px(5.))
                    .border_2()
                    .border_color(p.text_subtle),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child(self.tr("Carregando comandos...", "Loading commands...")),
            )
    }

    fn item_slash(
        &self,
        flat: usize,
        cmd: &CommandInfo,
        grupo: Grupo,
        ativo: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("slash-item", flat))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(if ativo {
                p.border_hover
            } else {
                transparent_black()
            })
            .when(ativo, |d| d.bg(p.bg_surface))
            .hover(move |s| s.bg(p.bg_surface))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.escolhe_slash_no_indice(flat, window, cx)
            }))
            .child(
                uma_linha(
                    div()
                        .flex_none()
                        .max_w(relative(0.42))
                        .font_family(FONTE_MONO)
                        .text_size(px(12.))
                        .text_color(p.text_primary),
                )
                .child(format!("/{}", cmd.name)),
            )
            .child(
                uma_linha(div().flex_1().min_w_0().text_size(px(12.)).text_color(p.text_muted))
                    .child(cmd.description.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .px_1()
                    .py(px(1.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(p.border_subtle)
                    .text_size(px(10.5))
                    .text_color(p.text_subtle)
                    .child(self.rotulo_origem(grupo)),
            )
    }

    fn rotulo_grupo(&self, grupo: Grupo) -> &'static str {
        match grupo {
            Grupo::Cli => self.tr("Comandos da CLI", "CLI commands"),
            Grupo::Global => self.tr("Skills globais", "Global skills"),
            Grupo::Projeto => self.tr("Skills do projeto", "Project skills"),
        }
    }

    fn rotulo_origem(&self, grupo: Grupo) -> &'static str {
        match grupo {
            Grupo::Cli => "CLI",
            Grupo::Global => "Global",
            Grupo::Projeto => self.tr("Projeto", "Project"),
        }
    }

    /// Card de comando acima do campo, dentro da caixa do composer (P10).
    pub(crate) fn render_card_comando(
        &self,
        nome: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let remover = self
            .tr("Remover comando {nome}", "Remove command {nome}")
            .replace("{nome}", nome);
        let cor = {
            let st = self.state.borrow();
            let cli = st
                .selected_session_id()
                .and_then(|id| st.sessions.get(id))
                .map(|s| s.info.cli.as_str())
                .unwrap_or("");
            crate::tab_beam::beam_color(cli)
        };
        div().flex().w_full().min_w_0().child(
            div()
                .relative()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .max_w(relative(1.))
                .py_0p5()
                .pl_2()
                .pr_1()
                .rounded(px(6.))
                .bg(p.bg_surface_elevated)
                .child(crate::tab_beam::render_beam(
                    self.beam_epoch,
                    cor,
                    true,
                    px(6.),
                    crate::tab_beam::CARD_BEAM,
                ))
                .child(
                    uma_linha(div().flex_none().max_w(px(260.)).font_family(FONTE_MONO).text_size(px(12.)).text_color(p.text_primary))
                        .child(format!("/{nome}")),
                )
                .child(
                    div()
                        .id("btn-slash-card-remover")
                        .flex_none()
                        .size(px(20.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.bg_surface))
                        .tooltip(dica(remover, p))
                        .on_click(cx.listener(|this, _, _, cx| this.remove_card(cx)))
                        .child(icon("icons/close.svg", px(12.), p.text_muted)),
                ),
        )
    }
}
