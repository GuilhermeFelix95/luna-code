//! Sidebar direita: rail de icones (44 px) + painel expansivel (Arquivos, Git, Terminal).

use crate::{
    diff_view,
    git_ops,
    icons::icon,
    prefs::Lang,
    syntax,
    terminal::TerminalEvent,
    tokens::Palette,
    LunaApp,
};
use gpui::{div, prelude::*, px, rgba, AsyncApp, Context, Focusable, MouseButton, MouseDownEvent, SharedString, WeakEntity, Window};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RightTab {
    Files,
    Git,
    Terminal,
}

impl LunaApp {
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

    /// Operação do Git em segundo plano. Mostra o retorno no painel, atualiza o painel e, se deu certo,
    /// roda `ao_concluir` (ex.: limpar a mensagem do commit).
    pub(crate) fn git_op(
        &mut self,
        cx: &mut Context<Self>,
        trabalho: impl FnOnce(&Path) -> Result<String, String> + Send + 'static,
        ao_concluir: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(root) = self.git_state.root.clone() else { return };
        Self::spawn_bg(cx, move || trabalho(&root), move |app, res, cx| {
            let res = res.and_then(|r| r);
            if res.is_ok() {
                ao_concluir(app, cx);
            }
            app.git_state.registra_resultado(res);
            app.refresh_git(cx);
            cx.notify();
        });
    }

    pub(crate) fn git_stage_path(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        self.git_op(
            cx,
            move |root| {
                let paths = [path];
                if staged { git_ops::unstage(root, &paths) } else { git_ops::stage(root, &paths) }
            },
            |_, _| {},
        );
    }

    pub(crate) fn select_git_file(&mut self, path: &str, staged: bool, cx: &mut Context<Self>) {
        if let Some(job) = self.git_state.select_file(path, staged) {
            self.inicia_diff_git(job, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_right_rail(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let has_git_changes = !self.git_state.files.is_empty();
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
            .child(rail_btn("right-files", "icons/folder.svg", self.right_tab == Some(RightTab::Files), false, p).on_click(
                cx.listener(|this, _, window, cx| {
                    this.toggle_right_tab(RightTab::Files, window, cx);
                }),
            ))
            .child(
                rail_btn(
                    "right-git",
                    "icons/git.svg",
                    self.right_tab == Some(RightTab::Git),
                    has_git_changes,
                    p,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_right_tab(RightTab::Git, window, cx);
                })),
            )
            .child(
                rail_btn("right-term", "icons/terminal.svg", self.right_tab == Some(RightTab::Terminal), false, p).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.toggle_right_tab(RightTab::Terminal, window, cx);
                    }),
                ),
            )
    }

    fn toggle_right_tab(&mut self, tab: RightTab, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn render_right_panel(&mut self, width: f32, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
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
                    .child(div().min_w_0().truncate().text_xs().text_color(p.text_subtle).child(sub)),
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
            RightTab::Git => self.render_git_body(p, cx),
            RightTab::Terminal => self.render_terminal_body(p, cx),
        };

        let resize_handle = div()
            .id("right-resize-handle")
            .flex_none()
            .w(px(5.))
            .h_full()
            .cursor_col_resize()
            .hover(move |s| s.bg(p.border_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let x: f32 = ev.position.x.into();
                    this.right_drag = Some((x, this.prefs.right_width));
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
                .flex()
                .child(resize_handle)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(235.))
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(header)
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
                        .child(div().min_w_0().truncate().child(label)),
                );
            }
        }

        div().flex_1().min_h_0().flex().flex_col().child(tree)
    }

    fn render_git_body(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut list_box = div()
            .id("right-git-files")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(5.))
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5();

        if self.git_state.files.is_empty() {
            list_box = list_box.child(div().p_2().text_xs().text_color(p.text_subtle).child("Nenhuma alteração pendente."));
        } else {
            for (idx, f) in self.git_state.files.iter().enumerate() {
                let is_sel = self
                    .git_state
                    .selected
                    .as_ref()
                    .is_some_and(|(sp, ss)| sp == &f.path && *ss == f.staged);
                let path_sel = f.path.clone();
                let staged = f.staged;
                let path_stage = f.path.clone();
                let badge_col = match f.code.as_str() {
                    "A" | "?" => p.status_idle,
                    "D" => p.status_error,
                    _ => p.status_working,
                };
                let stage_lbl = if staged { "−" } else { "+" };

                list_box = list_box.child(
                    div()
                        .id(("git-file", idx))
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .text_xs()
                        .when(is_sel, |d| d.bg(p.bg_surface_elevated))
                        .hover(move |s| s.bg(p.bg_surface_elevated))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_git_file(&path_sel, staged, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(if is_sel { p.text_primary } else { p.text_muted })
                                .child(f.path.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(badge_col)
                                        .child(if staged { format!("{}·S", f.code) } else { f.code.clone() }),
                                )
                                .when(self.git_state.is_repo, |d| {
                                    d.child(
                                        div()
                                            .id(("git-stage-btn", idx))
                                            .px_1p5()
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(p.border_subtle)
                                            .text_color(p.text_muted)
                                            .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.git_stage_path(path_stage.clone(), staged, cx);
                                            }))
                                            .child(stage_lbl),
                                    )
                                }),
                        ),
                );
            }
        }

        let mut col = div().flex_1().min_h_0().flex().flex_col().child(list_box);

        if !self.git_state.diff_lines.is_empty() {
            col = col.child(diff_view::render_diff_lines("git-diff-scroll", &self.git_state.diff_lines, px(180.), p));
        }

        if self.git_state.is_repo {
            let mut footer = div()
                .flex_none()
                .p_2()
                .border_t_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap_1p5();
            if let Some(fb) = &self.git_state.feedback {
                footer = footer.child(div().text_xs().text_color(p.text_muted).child(fb.clone()));
            }
            footer = footer.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(p.bg_base)
                            .border_1()
                            .border_color(p.border_subtle)
                            .child(self.git_commit_input.clone()),
                    )
                    .child(
                        div()
                            .id("git-stage-all")
                            .flex_none()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_xs()
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.git_op(cx, git_ops::stage_all, |_, _| {});
                            }))
                            .child("+All"),
                    )
                    .child(
                        div()
                            .id("git-commit-btn")
                            .flex_none()
                            .px_2p5()
                            .py_1()
                            .rounded(px(6.))
                            .bg(p.text_primary)
                            .text_color(p.text_primary_fg)
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let msg = this.git_commit_input.read(cx).text().to_string();
                                this.git_op(
                                    cx,
                                    move |root| git_ops::commit(root, &msg),
                                    |app, cx| app.git_commit_input.update(cx, |inp, cx| inp.set_text("", cx)),
                                );
                            }))
                            .child("Commit"),
                    ),
            );
            col = col.child(footer);
        }

        col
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

fn rail_btn(id: &'static str, icon_path: &'static str, active: bool, badge: bool, p: Palette) -> gpui::Stateful<gpui::Div> {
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
        .when(badge, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(3.))
                    .right(px(3.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(p.status_working),
            )
        })
}
