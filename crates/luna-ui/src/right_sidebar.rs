//! Sidebar direita: rail de icones (44 px) + painel expansivel (Arquivos, Git, Terminal).

use crate::text_clip::UmaLinha;
use crate::{
    icons::icon,
    layout_responsivo::{badge_label, clamp_right_width, largura_janela},
    prefs::Lang,
    syntax,
    terminal::TerminalEvent,
    tokens::{self, Palette},
    LunaApp,
};
use gpui::{div, prelude::*, px, rgba, AsyncApp, Context, Focusable, MouseButton, MouseDownEvent, SharedString, WeakEntity, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RightTab {
    Files,
    Git,
    Terminal,
}

/// G2.24: a janela voltar a ficar ativa atualiza o Git só com o painel Git aberto.
pub fn atualiza_git_ao_ativar(janela_ativa: bool, aba: Option<RightTab>) -> bool {
    janela_ativa && aba == Some(RightTab::Git)
}

impl LunaApp {
    /// Chamado quando a ativação da janela muda (G2.24).
    pub(crate) fn ao_mudar_ativacao_janela(&mut self, janela_ativa: bool, cx: &mut Context<Self>) {
        if atualiza_git_ao_ativar(janela_ativa, self.right_tab) {
            self.refresh_git(cx);
        }
    }

    pub(crate) fn sync_right_workspace(&mut self, cx: &mut Context<Self>) {
        let root = self
            .state
            .borrow()
            .active_workspace()
            .map(|w| std::path::PathBuf::from(&w.info.path));
        self.files_state.sync_root(root.as_deref());
        if self.git_state.sync_root(root.as_deref()) {
            self.refresh_git(cx);
        }
    }

    pub(crate) fn select_git_file(&mut self, path: &str, staged: bool, cx: &mut Context<Self>) {
        if let Some(job) = self.git_state.select_file(path, staged) {
            self.inicia_diff_git(job, cx);
        }
        cx.notify();
    }

    /// Fecha o painel guardando a aba para o slide de saída. Mesmo efeito de clicar no ícone ativo.
    pub(crate) fn fecha_painel_direito(&mut self) {
        self.git_state.confirmacao.cancela();
        if let Some(tab) = self.right_tab.take() {
            self.right_last_tab = Some(tab);
        }
    }

    /// Fundo escurecido do painel sobreposto (janela estreita). Cobre a janela, exceto o rail direito.
    /// Label de acessibilidade do design: "Fechar painel".
    pub(crate) fn render_painel_backdrop(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id("right-backdrop")
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right(tokens::SIDEBAR_RAIL_WIDTH)
            .bg(p.modal_backdrop)
            .occlude()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.fecha_painel_direito();
                cx.notify();
            }))
    }

    pub(crate) fn render_right_rail(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        // Badge do Git: contagem de alterações (`ui/design.md` Decisões 22). Label de acessibilidade: "Painel direito".
        let badge_git = badge_label(self.git_state.files.len());
        div()
            .flex_none()
            .w(px(44.))
            .h_full()
            .bg(p.bg_surface)
            .border_l_1()
            .border_color(p.border_subtle)
            .py_2p5()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(rail_btn("right-files", "icons/folder.svg", self.right_tab == Some(RightTab::Files), None, p).on_click(
                cx.listener(|this, _, window, cx| {
                    this.toggle_right_tab(RightTab::Files, window, cx);
                }),
            ))
            .child(
                rail_btn("right-git", "icons/git.svg", self.right_tab == Some(RightTab::Git), badge_git, p).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.toggle_right_tab(RightTab::Git, window, cx);
                    }),
                ),
            )
            .child(
                rail_btn("right-term", "icons/terminal.svg", self.right_tab == Some(RightTab::Terminal), None, p).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.toggle_right_tab(RightTab::Terminal, window, cx);
                    }),
                ),
            )
    }

    fn toggle_right_tab(&mut self, tab: RightTab, window: &mut Window, cx: &mut Context<Self>) {
        // Trocar de aba cancela a confirmação de descarte armada (G2).
        self.git_state.confirmacao.cancela();
        if self.right_tab == Some(tab) {
            self.right_last_tab = Some(tab);
            self.right_tab = None;
        } else {
            self.sync_right_workspace(cx);
            match tab {
                RightTab::Files => self.files_state.refresh(),
                RightTab::Git => self.refresh_git(cx),
                RightTab::Terminal => {
                    self.ensure_terminal(cx);
                    let h = self.term_input.read(cx).focus_handle(cx);
                    window.focus(&h);
                }
            }
            self.right_tab = Some(tab);
            self.right_last_tab = Some(tab);
        }
        cx.notify();
    }

    fn terminal_cwd(&self) -> std::path::PathBuf {
        self.state
            .borrow()
            .active_workspace()
            .map(|w| std::path::PathBuf::from(&w.info.path))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")))
    }

    fn spawn_terminal_reader(&self, rx: async_channel::Receiver<TerminalEvent>, cx: &mut Context<Self>) {
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            while let Ok(ev) = rx.recv().await {
                let ok = this.update(cx, |app, cx| {
                    match ev {
                        TerminalEvent::Output(txt) => app.term_state.append_output(&txt),
                        TerminalEvent::Exited => {
                            app.term_state.running = false;
                            app.term_state.append_output("\n[processo encerrado]\n");
                        }
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn ensure_terminal(&mut self, cx: &mut Context<Self>) {
        let cwd = self.terminal_cwd();
        if let Some(rx) = self.term_state.ensure_started(&cwd) {
            self.spawn_terminal_reader(rx, cx);
        }
    }

    pub(crate) fn restart_terminal(&mut self, cx: &mut Context<Self>) {
        let cwd = self.terminal_cwd();
        self.term_state.clear();
        if let Some(rx) = self.term_state.start(&cwd) {
            self.spawn_terminal_reader(rx, cx);
        }
    }

    pub(crate) fn send_terminal_line(&mut self, line: String, cx: &mut Context<Self>) {
        self.ensure_terminal(cx);
        self.term_state.send_line(&line);
        self.term_input.update(cx, |inp, cx| inp.set_text("", cx));
        cx.notify();
    }

    /// `overlay`: painel sobreposto (janela estreita), com sombra; senão empurra o chat.
    pub(crate) fn render_right_panel(&mut self, width: f32, overlay: bool, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let tab = self.right_tab.or(self.right_last_tab)?;
        if width <= 0.5 {
            return None;
        }
        self.sync_right_workspace(cx);

        let (title, sub) = match tab {
            RightTab::Files => (
                match self.prefs.lang {
                    Lang::PtBr => "Arquivos",
                    Lang::En => "Files",
                },
                self.files_state
                    .root
                    .as_ref()
                    .and_then(|r| r.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "—".into()),
            ),
            RightTab::Git => (
                if self.git_state.is_repo { "Git" } else { "Alterações" },
                if self.git_state.is_repo {
                    format!("{} · {}", self.git_state.branch, self.git_state.files.len())
                } else {
                    format!("Snapshot · {}", self.git_state.files.len())
                },
            ),
            RightTab::Terminal => ("Terminal", "shell".into()),
        };

        let header = div()
            .flex_none()
            .h(px(44.))
            .px_3()
            .border_b_1()
            .border_color(p.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .min_w_0()
                    .child(div().text_xs().text_color(p.text_primary).child(title))
                    .child(div().min_w_0().uma_linha().text_xs().text_color(p.text_subtle).child(sub)),
            )
            .child(
                div()
                    .id("right-refresh")
                    .flex_none()
                    .size(px(24.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface_elevated))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sync_right_workspace(cx);
                        match tab {
                            RightTab::Files => this.files_state.refresh(),
                            RightTab::Git => this.refresh_git(cx),
                            RightTab::Terminal => this.restart_terminal(cx),
                        }
                        cx.notify();
                    }))
                    .child(icon("icons/refresh.svg", px(13.), p.text_muted)),
            );

        let body = match tab {
            RightTab::Files => self.render_files_body(p, cx),
            RightTab::Git => self.render_git_panel(p, cx),
            RightTab::Terminal => self.render_terminal_body(p, cx),
        };

        let resize_handle = div()
            .id("right-resize-handle")
            .flex_none()
            .w(px(tokens::RIGHT_RESIZE_HANDLE_WIDTH))
            .h_full()
            .cursor_col_resize()
            .hover(move |s| s.bg(p.border_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let x: f32 = ev.position.x.into();
                    // Início do arraste: a largura exibida (já limitada pela janela), não a preferência bruta.
                    let start_w = clamp_right_width(this.prefs.right_width, largura_janela(window));
                    this.right_drag = Some((x, start_w));
                    cx.stop_propagation();
                }),
            );

        Some(
            div()
                .flex_none()
                .w(px(width))
                .h_full()
                .overflow_hidden()
                .bg(p.bg_surface)
                .border_l_1()
                .border_color(p.border_subtle)
                .when(overlay, |d| d.shadow(vec![tokens::sombra_painel_direito()]))
                .flex()
                .child(resize_handle)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(tokens::RIGHT_PANEL_MIN_WIDTH - tokens::RIGHT_RESIZE_HANDLE_WIDTH))
                        .h_full()
                        .flex()
                        .flex_col()
                        .when(tab != RightTab::Git, |d| d.child(header))
                        .child(body),
                ),
        )
    }

    fn render_files_body(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut tree = div()
            .id("right-files-tree")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(5.))
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5();

        if let Some(err) = &self.files_state.error {
            tree = tree.child(div().p_2().text_xs().text_color(p.text_subtle).child(err.clone()));
        } else if self.files_state.entries.is_empty() {
            tree = tree.child(div().p_2().text_xs().text_color(p.text_subtle).child("Pasta vazia."));
        } else {
            for (idx, entry) in self.files_state.entries.iter().enumerate() {
                let is_sel = self.file_editor.path.as_ref() == Some(&entry.path);
                let path = entry.path.clone();
                let is_dir = entry.is_dir;
                let prefix = if is_dir {
                    if entry.expanded { "▾ " } else { "▸ " }
                } else {
                    ""
                };
                let label = format!("{prefix}{}", entry.name);
                let indent = px(8. + (entry.depth as f32) * 14.);
                let badge = (!is_dir).then(|| syntax::file_badge(&entry.name));

                tree = tree.child(
                    div()
                        .id(("file-entry", idx))
                        .w_full()
                        .pl(indent)
                        .pr_2()
                        .py_1()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(if is_sel || is_dir { p.text_primary } else { p.text_muted })
                        .when(is_sel, |d| d.bg(p.bg_surface_elevated))
                        .hover(move |s| s.bg(p.bg_surface_elevated).text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_dir {
                                this.files_state.toggle_dir(&path);
                                cx.notify();
                            } else {
                                this.files_state.select_file(&path);
                                this.open_file_split(&path, cx);
                            }
                        }))
                        .when_some(badge, |d, (tag, fg, bg)| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .rounded(px(3.))
                                    .bg(bg)
                                    .text_size(px(9.))
                                    .text_color(fg)
                                    .child(tag),
                            )
                        })
                        .child(div().min_w_0().uma_linha().child(label)),
                );
            }
        }

        div().flex_1().min_h_0().flex().flex_col().child(tree)
    }

    fn render_terminal_body(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let out_text = if let Some(err) = &self.term_state.error {
            err.clone()
        } else if self.term_state.output.is_empty() {
            "Iniciando shell...".to_string()
        } else {
            self.term_state.output.clone()
        };

        let toolbar = div()
            .flex_none()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(p.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .text_color(if self.term_state.running { p.status_idle } else { p.text_subtle })
                    .child(if self.term_state.running { "● ativo" } else { "○ parado" }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("term-ctrl-c")
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_xs()
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cwd = this.terminal_cwd();
                                if let Some(rx) = this.term_state.interrupt_restart(&cwd) {
                                    this.spawn_terminal_reader(rx, cx);
                                }
                                cx.notify();
                            }))
                            .child("Ctrl+C"),
                    )
                    .child(
                        div()
                            .id("term-clear")
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_xs()
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.term_state.clear();
                                cx.notify();
                            }))
                            .child("Limpar"),
                    ),
            );

        let cwd_prompt = format!("{}>", self.terminal_cwd().display());
        let output_box = div()
            .id("right-term-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(5.))
            .bg(p.bg_code_block)
            .p_2p5()
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                this.ensure_terminal(cx);
                let h = this.term_input.read(cx).focus_handle(cx);
                window.focus(&h);
                cx.notify();
            }))
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(p.text_muted).child(out_text))
            .child(
                div()
                    .w_full()
                    .min_h(px(22.))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().flex_none().text_xs().text_color(p.text_bold_accent).child(cwd_prompt))
                    .child(div().flex_1().min_w_0().child(self.term_input.clone())),
            );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(output_box)
    }
}

fn rail_btn(id: &'static str, icon_path: &'static str, active: bool, badge: Option<String>, p: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .relative()
        .size(px(30.))
        .rounded(px(7.))
        .border_1()
        .border_color(if active { p.border_hover } else { rgba(0x00000000).into() })
        .bg(if active { p.bg_surface_elevated } else { rgba(0x00000000).into() })
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(p.bg_surface_elevated))
        .child(icon(icon_path, px(15.), if active { p.text_primary } else { p.text_muted }))
        // Badge de contagem: cores só dos tokens (`text-primary` sobre `text-primary-fg`, par de botão primário).
        .when_some(badge, |d, texto| {
            d.child(
                div()
                    .absolute()
                    .top(px(-5.))
                    .right(px(-6.))
                    .min_w(px(15.))
                    .h(px(15.))
                    .px_1()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(p.text_primary)
                    .text_color(p.text_primary_fg)
                    .text_size(px(11.))
                    .child(texto),
            )
        })
}

#[cfg(test)]
mod tests_foco_git {
    use super::{atualiza_git_ao_ativar, RightTab};

    #[test]
    fn atualiza_so_com_janela_ativa_e_painel_git_aberto() {
        assert!(atualiza_git_ao_ativar(true, Some(RightTab::Git)));
        assert!(!atualiza_git_ao_ativar(false, Some(RightTab::Git)), "janela perdendo o foco não lê");
        assert!(!atualiza_git_ao_ativar(true, None), "painel fechado não lê o Git");
        assert!(!atualiza_git_ao_ativar(true, Some(RightTab::Files)));
        assert!(!atualiza_git_ao_ativar(true, Some(RightTab::Terminal)));
    }
}
