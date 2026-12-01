//! `luna-app`: interface gráfica (GPUI) do Luna Code. Cliente do daemon via `luna_ipc::Client`.
//! Especificação visual: `specs/ui/design.md` e `specs/ui/tokens.md`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod icons;
mod models;
mod prefs;
mod state;
mod text_input;
mod tokens;

use bridge::{spawn_bridge, BridgeCmd, BridgeMsg};
use gpui::{
    actions, div, list, prelude::*, px, rgb, rgba, size, App, Application, AsyncApp, Bounds, Context, Entity, FocusHandle,
    Focusable, KeyBinding, ListAlignment, ListState, PathPromptOptions, SharedString, TitlebarOptions, WeakEntity, Window,
    WindowBounds, WindowOptions,
};
use icons::{cli_brand_color, cli_display_name, cli_icon_path, icon, LunaAssets};
use luna_protocol::Decision;
use models::fallback_models;
use prefs::{Lang, UserPrefs, EFFORTS};
use state::{AppState, ChatItem, ItemKind};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use text_input::{SubmitEvent, TextInput};
use tokens::{Palette, ThemeMode};
use tokio::sync::mpsc::UnboundedSender;

actions!(luna_app, [OpenSearch, CloseModal, ToggleSidebar]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modal {
    None,
    NewSession,
    Search,
    Settings,
    Rename,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsSection {
    Themes,
    Languages,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Popover {
    None,
    AddAgent,
    Model,
    Effort,
}

const CLIS: [&str; 4] = ["claude", "codex", "opencode", "gemini"];

struct LunaApp {
    state: Rc<RefCell<AppState>>,
    prefs: UserPrefs,
    models: HashMap<String, Vec<String>>,
    list_state: ListState,
    composer: Entity<TextInput>,
    search_input: Entity<TextInput>,
    rename_input: Entity<TextInput>,
    rename_target: Option<String>,
    picked_cwd: String,
    modal: Modal,
    settings_section: SettingsSection,
    popover: Popover,
    new_cli: &'static str,
    cmd: UnboundedSender<BridgeCmd>,
    focus: FocusHandle,
}

impl LunaApp {
    fn new(cx: &mut Context<Self>, cmd: UnboundedSender<BridgeCmd>, ui_rx: async_channel::Receiver<BridgeMsg>) -> Self {
        let prefs = UserPrefs::load();
        let state = Rc::new(RefCell::new(AppState::default()));
        let list_state = ListState::new(0, ListAlignment::Bottom, px(400.));
        let picked_cwd = prefs
            .last_cwd
            .clone()
            .filter(|p| std::path::Path::new(p).is_dir())
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| ".".into())
            });

        let text_col = if prefs.theme == ThemeMode::Light { 0x0F172A } else { 0xEEF3F8 };
        let composer = cx.new(|cx| {
            let mut t = TextInput::new(cx, "Enviar instrucao... (Enter envia)");
            t.set_text_color(text_col, cx);
            t
        });
        let search_input = cx.new(|cx| {
            let mut t = TextInput::new(cx, "Buscar no historico entre CLIs...");
            t.set_text_color(text_col, cx);
            t
        });
        let rename_input = cx.new(|cx| {
            let mut t = TextInput::new(cx, "Novo nome da sessao...");
            t.set_text_color(text_col, cx);
            t
        });

        cx.subscribe(&composer, |this: &mut LunaApp, _, ev: &SubmitEvent, cx| {
            this.send_prompt(ev.0.clone(), cx);
        })
        .detach();

        cx.subscribe(&rename_input, |this: &mut LunaApp, _, ev: &SubmitEvent, cx| {
            this.commit_rename(ev.0.clone(), cx);
        })
        .detach();

        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            while let Ok(msg) = ui_rx.recv().await {
                if this.update(cx, |app, cx| app.on_bridge(msg, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            state,
            prefs,
            models: HashMap::new(),
            list_state,
            composer,
            search_input,
            rename_input,
            rename_target: None,
            picked_cwd,
            modal: Modal::None,
            settings_section: SettingsSection::Themes,
            popover: Popover::None,
            new_cli: "claude",
            cmd,
            focus: cx.focus_handle(),
        }
    }

    fn palette(&self) -> Palette {
        Palette::for_mode(self.prefs.theme)
    }

    fn tr<'a>(&self, pt: &'a str, en: &'a str) -> &'a str {
        match self.prefs.lang {
            Lang::PtBr => pt,
            Lang::En => en,
        }
    }

    fn sync_input_theme(&mut self, cx: &mut Context<Self>) {
        let col = if self.prefs.theme == ThemeMode::Light { 0x0F172A } else { 0xEEF3F8 };
        self.composer.update(cx, |t, cx| t.set_text_color(col, cx));
        self.search_input.update(cx, |t, cx| t.set_text_color(col, cx));
        self.rename_input.update(cx, |t, cx| t.set_text_color(col, cx));
    }

    fn models_for(&self, cli: &str) -> Vec<String> {
        self.models
            .get(cli)
            .cloned()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| fallback_models(cli))
    }

    fn send_prompt(&mut self, raw: String, cx: &mut Context<Self>) {
        let text = raw.trim().to_string();
        if text.is_empty() {
            return;
        }
        let sid = {
            let mut st = self.state.borrow_mut();
            let Some(s) = st.selected_mut() else { return };
            s.push_user(text.clone());
            s.info.session_id.clone()
        };
        let _ = self.cmd.send(BridgeCmd::Prompt { session_id: sid, text });
        self.sync_list_len(true);
        cx.notify();
    }

    fn active_cwd(&self) -> String {
        self.state
            .borrow()
            .selected()
            .map(|s| s.info.cwd.clone())
            .unwrap_or_else(|| self.picked_cwd.clone())
    }

    fn create_session_with_prefs(&mut self, cli: &str, cwd: String) {
        self.picked_cwd = cwd.clone();
        self.prefs.last_cwd = Some(cwd.clone());
        self.prefs.save();
        let avail = self.models_for(cli);
        let model = Some(self.prefs.model_for(cli, &avail));
        let effort = Some(self.prefs.effort.clone());
        let allow_all = self.prefs.allow_all;
        let _ = self.cmd.send(BridgeCmd::CreateSession {
            cli: cli.to_string(),
            cwd,
            model,
            effort,
            allow_all,
        });
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.tr("Escolher pasta do workspace", "Choose workspace folder").into()),
        });
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |app, cx| {
                    let s = dir.display().to_string();
                    app.picked_cwd = s.clone();
                    app.prefs.last_cwd = Some(s);
                    app.prefs.save();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn commit_rename(&mut self, raw: String, cx: &mut Context<Self>) {
        if let Some(sid) = self.rename_target.take()
            && let Some(sref) = self.state.borrow_mut().rename_session(&sid, raw.clone())
        {
            self.prefs.session_titles.insert(sref, raw.trim().to_string());
            self.prefs.save();
        }
        self.modal = Modal::None;
        cx.notify();
    }

    fn sync_list_len(&mut self, scroll_bottom: bool) {
        let len = self.state.borrow().selected().map(|s| s.items.len()).unwrap_or(0);
        self.list_state.reset(len);
        if scroll_bottom && len > 0 {
            self.list_state.scroll_to_reveal_item(len - 1);
        }
    }

    fn on_bridge(&mut self, msg: BridgeMsg, cx: &mut Context<Self>) {
        let mut st = self.state.borrow_mut();
        match msg {
            BridgeMsg::Connected { daemon_version, sessions } => {
                st.daemon_version = Some(daemon_version);
                st.banner_error = None;
                for s in sessions {
                    let saved = self.prefs.session_titles.get(&s.session_ref).cloned();
                    st.upsert_session(s, saved);
                }
            }
            BridgeMsg::ModelsLoaded(map) => {
                self.models = map;
                cx.notify();
                return;
            }
            BridgeMsg::SessionCreated { session } => {
                let sid = session.session_id.clone();
                let saved = self.prefs.session_titles.get(&session.session_ref).cloned();
                st.upsert_session(session, saved);
                if let Some(sv) = st.sessions.get_mut(&sid) {
                    sv.allow_all = self.prefs.allow_all;
                }
                st.selected_session = Some(sid);
                st.banner_error = None;
            }
            BridgeMsg::DaemonEvent { session_id, seq, event } => {
                let is_selected = st.selected_session.as_deref() == Some(session_id.as_str());
                if let Some(s) = st.sessions.get_mut(&session_id) {
                    let prev_len = s.items.len();
                    s.apply_event(seq, event);
                    if is_selected {
                        let new_len = s.items.len();
                        drop(st);
                        if new_len > prev_len {
                            self.list_state.splice(prev_len..prev_len, new_len - prev_len);
                            self.list_state.scroll_to_reveal_item(new_len - 1);
                        }
                        cx.notify();
                        return;
                    }
                }
            }
            BridgeMsg::SessionClosed { session_id } => {
                st.remove_session(&session_id);
                drop(st);
                self.sync_list_len(false);
                cx.notify();
                return;
            }
            BridgeMsg::EventsLagged => {}
            BridgeMsg::Error(err) => {
                st.banner_error = Some(err);
            }
        }
        drop(st);
        self.sync_list_len(true);
        cx.notify();
    }

    fn open_new_session(&mut self, preset_cwd: Option<String>, cx: &mut Context<Self>) {
        if let Some(cwd) = preset_cwd {
            self.picked_cwd = cwd;
        }
        self.popover = Popover::None;
        self.modal = Modal::NewSession;
        cx.notify();
    }

    fn open_rename(&mut self, sid: String, current_title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_target = Some(sid);
        self.rename_input.update(cx, |inp, cx| inp.set_text(&current_title, cx));
        self.modal = Modal::Rename;
        let h = self.rename_input.read(cx).focus_handle(cx);
        window.focus(&h);
        cx.notify();
    }

    fn open_search(&mut self, _: &OpenSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = Popover::None;
        self.modal = Modal::Search;
        let handle = self.search_input.read(cx).focus_handle(cx);
        window.focus(&handle);
        cx.notify();
    }

    fn close_overlays(&mut self, _: &CloseModal, _window: &mut Window, cx: &mut Context<Self>) {
        if self.modal != Modal::None || self.popover != Popover::None {
            self.modal = Modal::None;
            self.popover = Popover::None;
            cx.notify();
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.sidebar_rail = !self.prefs.sidebar_rail;
        self.prefs.save();
        cx.notify();
    }
}

impl Focusable for LunaApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn btn_primary(id: &'static str, label: &str, p: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .px_3()
        .py_1()
        .rounded(px(6.))
        .bg(p.text_primary)
        .text_color(p.text_primary_fg)
        .text_xs()
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .child(label.to_string())
}

fn btn_ghost(id: &'static str, label: &str, danger: bool, p: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .px_2p5()
        .py_1()
        .rounded(px(6.))
        .border_1()
        .border_color(p.border_subtle)
        .text_color(p.text_muted)
        .text_xs()
        .cursor_pointer()
        .hover(move |s| {
            let color = if danger { p.status_error } else { p.text_primary };
            s.border_color(p.border_hover).text_color(color)
        })
        .child(label.to_string())
}

fn render_chat_item(
    idx: usize,
    item: &ChatItem,
    state: Rc<RefCell<AppState>>,
    p: Palette,
    cx: &mut Context<LunaApp>,
) -> gpui::AnyElement {
    let row = match &item.kind {
        ItemKind::User => div().flex().justify_end().child(
            div()
                .max_w(px(560.))
                .px_3()
                .py_2()
                .rounded(px(10.))
                .bg(p.bg_surface_elevated)
                .text_color(p.text_primary)
                .text_sm()
                .child(item.text.clone()),
        ),
        ItemKind::Assistant => div().text_color(p.text_primary).text_sm().child(item.text.clone()),
        ItemKind::System => div()
            .px_3()
            .py_2()
            .rounded(px(7.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.perm_border)
            .text_color(p.allow_all_text)
            .text_xs()
            .child(item.text.clone()),
        ItemKind::Reasoning => render_compact_row(
            idx,
            "Raciocinio",
            &item.text,
            if item.expanded { "recolher" } else { "expandir" },
            false,
            item.expanded,
            &item.text,
            state,
            p,
            cx,
        ),
        ItemKind::Tool { name, status } => {
            let body = if item.text.is_empty() { item.detail.clone() } else { item.text.clone() };
            render_compact_row(idx, name, &item.detail, status, status == "completed", item.expanded, &body, state, p, cx)
        }
    };

    div().w_full().py_1p5().child(row).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_compact_row(
    idx: usize,
    name: &str,
    preview: &str,
    status: &str,
    ok: bool,
    expanded: bool,
    body: &str,
    state: Rc<RefCell<AppState>>,
    p: Palette,
    cx: &mut Context<LunaApp>,
) -> gpui::Div {
    let status_color = if ok { p.status_idle } else { p.text_subtle };
    let head = div()
        .id(("compact-head", idx))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_2p5()
        .py_1p5()
        .cursor_pointer()
        .on_click(cx.listener(move |_, _: &gpui::ClickEvent, _, cx| {
            if let Some(s) = state.borrow_mut().selected_mut()
                && let Some(it) = s.items.get_mut(idx)
            {
                it.expanded = !it.expanded;
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .child(div().flex_none().text_xs().text_color(p.text_primary).child(name.to_string()))
                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(p.text_subtle).child(preview.to_string())),
        )
        .child(div().flex_none().text_xs().text_color(status_color).child(status.to_string()));

    let mut box_div = div()
        .rounded(px(7.))
        .bg(p.bg_surface)
        .border_1()
        .border_color(if expanded { p.border_subtle } else { rgba(0x00000000).into() })
        .hover(move |s| s.border_color(p.border_subtle))
        .child(head);

    if expanded && !body.is_empty() {
        box_div = box_div.child(
            div()
                .px_2p5()
                .py_2()
                .border_t_1()
                .border_color(p.border_subtle)
                .bg(p.bg_code_block)
                .text_xs()
                .text_color(p.text_muted)
                .child(body.to_string()),
        );
    }
    box_div
}

impl Render for LunaApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let sidebar = self.render_sidebar(p, cx);
        let main = self.render_main(p, cx);
        let modal = self.render_modal(p, cx);

        let mut root = div()
            .id("luna-root")
            .relative()
            .flex()
            .size_full()
            .bg(p.bg_base)
            .text_color(p.text_primary)
            .key_context("LunaApp")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::open_search))
            .on_action(cx.listener(Self::close_overlays))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.popover != Popover::None {
                    this.popover = Popover::None;
                    cx.notify();
                }
            }))
            .child(sidebar)
            .child(main);

        if let Some(m) = modal {
            root = root.child(m);
        }
        root
    }
}

impl LunaApp {
    fn render_sidebar(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let st = self.state.borrow();
        let selected_id = st.selected_session.clone();
        let active_cwd = self.active_cwd();
        let daemon_text = match &st.daemon_version {
            Some(v) => format!("daemon · v{v}"),
            None => self.tr("conectando...", "connecting...").into(),
        };
        let daemon_dot = if st.daemon_version.is_some() { p.status_idle } else { p.status_working };

        if self.prefs.sidebar_rail {
            let active_dot = st.selected().map(|s| p.status_color(s.info.status)).unwrap_or(p.text_subtle);
            return div()
                .flex()
                .flex_col()
                .items_center()
                .w(tokens::SIDEBAR_RAIL_WIDTH)
                .flex_none()
                .h_full()
                .bg(p.bg_base)
                .border_r_1()
                .border_color(p.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .py_3()
                        .flex_1()
                        .child(
                            div()
                                .id("rail-expand")
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.bg_surface))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.prefs.sidebar_rail = false;
                                    this.prefs.save();
                                    cx.notify();
                                }))
                                .child(icon("icons/panel.svg", px(15.), p.text_muted)),
                        )
                        .child(
                            div()
                                .id("rail-new")
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.bg_surface))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_new_session(None, cx);
                                }))
                                .child(icon("icons/plus.svg", px(15.), p.text_muted)),
                        )
                        .child(
                            div()
                                .id("rail-search")
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.bg_surface))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_search(&OpenSearch, window, cx);
                                }))
                                .child(icon("icons/search.svg", px(14.), p.text_muted)),
                        )
                        .child(div().mt_2().size(px(8.)).rounded_full().bg(active_dot)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .py_3()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .w_full()
                        .child(
                            div()
                                .id("rail-settings")
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.bg_surface))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal = Modal::Settings;
                                    cx.notify();
                                }))
                                .child(icon("icons/settings.svg", px(14.), p.text_muted)),
                        )
                        .child(div().size(px(6.)).rounded_full().bg(daemon_dot)),
                );
        }

        // Spaces (estilo Herdr)
        let mut spaces_box = div().flex().flex_col().gap_0p5().px_2().pb_2();
        for (wi, ws) in st.workspaces.iter().enumerate() {
            let is_active = ws.cwd == active_cwd;
            let initial: String = ws.name.chars().take(1).collect::<String>().to_uppercase();
            let first_sid = ws.session_ids.first().cloned();
            spaces_box = spaces_box.child(
                div()
                    .id(("space-row", wi))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(is_active, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                    .when(!is_active, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(sid) = first_sid.clone() {
                            this.state.borrow_mut().selected_session = Some(sid);
                            this.sync_list_len(true);
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(18.))
                            .rounded(px(5.))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(initial),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_xs().child(ws.name.clone())),
            );
        }
        if st.workspaces.is_empty() {
            spaces_box = spaces_box.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(p.text_subtle)
                    .child(self.tr("Clique + para abrir uma pasta", "Click + to open a folder")),
            );
        }

        // Agents (sessoes, estilo Herdr com renomear/excluir no hover)
        let mut agents_box = div().flex().flex_col().gap_0p5().flex_1().overflow_y_hidden().px_2().pb_2();
        for sid in &st.order {
            let Some(s) = st.sessions.get(sid) else { continue };
            let is_sel = selected_id.as_deref() == Some(sid.as_str());
            let sid_click = sid.clone();
            let sid_ren = sid.clone();
            let sid_del = sid.clone();
            let title_ren = s.title.clone();
            let label = format!("{} · {}", s.space_name(), s.title);
            let cli_color = cli_brand_color(&s.info.cli, p.text_primary);

            agents_box = agents_box.child(
                div()
                    .id(SharedString::from(format!("agent-{sid}")))
                    .group("agent_row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(is_sel, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                    .when(!is_sel, |d| d.text_color(p.text_muted).hover(move |st| st.bg(p.bg_surface).text_color(p.text_primary)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.borrow_mut().selected_session = Some(sid_click.clone());
                        this.sync_list_len(true);
                        cx.notify();
                    }))
                    .child(div().flex_none().child(icon(cli_icon_path(&s.info.cli), px(13.), cli_color)))
                    .child(div().flex_1().min_w_0().truncate().text_xs().child(label))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().size(px(6.)).rounded_full().bg(p.status_color(s.info.status)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_0p5()
                                    .invisible()
                                    .group_hover("agent_row", |st| st.visible())
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ren-{sid}")))
                                            .size(px(18.))
                                            .rounded(px(4.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(move |st| st.bg(p.bg_surface_elevated))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.open_rename(sid_ren.clone(), title_ren.clone(), window, cx);
                                            }))
                                            .child(icon("icons/edit.svg", px(11.), p.text_muted)),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("del-{sid}")))
                                            .size(px(18.))
                                            .rounded(px(4.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(move |st| st.bg(p.bg_surface_elevated))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let _ = this.cmd.send(BridgeCmd::CloseSession { session_id: sid_del.clone() });
                                                this.state.borrow_mut().remove_session(&sid_del);
                                                this.sync_list_len(false);
                                                cx.notify();
                                            }))
                                            .child(icon("icons/trash.svg", px(11.), p.status_error)),
                                    ),
                            ),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .w(tokens::SIDEBAR_WIDTH)
            .flex_none()
            .h_full()
            .bg(p.bg_base)
            .border_r_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(44.))
                    .px_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon("icons/luna.svg", px(15.), p.text_primary))
                            .child(div().text_sm().text_color(p.text_primary).child("Luna Code")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .child(
                                div()
                                    .id("top-search")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.bg_surface))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_search(&OpenSearch, window, cx);
                                    }))
                                    .child(icon("icons/search.svg", px(13.), p.text_muted)),
                            )
                            .child(
                                div()
                                    .id("collapse-sidebar")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.bg_surface))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prefs.sidebar_rail = true;
                                        this.prefs.save();
                                        cx.notify();
                                    }))
                                    .child(icon("icons/panel.svg", px(14.), p.text_muted)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .text_xs()
                    .text_color(p.text_subtle)
                    .child("Spaces")
                    .child(
                        div()
                            .id("add-space")
                            .size(px(22.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.bg_surface))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_new_session(None, cx);
                            }))
                            .child(icon("icons/plus.svg", px(13.), p.text_muted)),
                    ),
            )
            .child(spaces_box)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(div().px_3().pt_2().pb_1().text_xs().text_color(p.text_subtle).child("Agents"))
                    .child(agents_box),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_2()
                    .py_2()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .id("open-settings")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .text_xs()
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Modal::Settings;
                                cx.notify();
                            }))
                            .child(icon("icons/settings.svg", px(13.), p.text_muted))
                            .child(self.tr("Configuracoes", "Settings")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .px_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(div().size(px(6.)).rounded_full().bg(daemon_dot))
                                    .child(daemon_text),
                            )
                            .child(div().w_full().truncate().text_xs().text_color(p.text_subtle).child(active_cwd)),
                    ),
            )
    }

    fn render_main(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let st = self.state.borrow();
        let banner_error = st.banner_error.clone();
        let selected = st.selected();
        let current_cli = selected.map(|s| s.info.cli.clone()).unwrap_or_else(|| self.new_cli.to_string());
        let avail_models = self.models_for(&current_cli);
        let current_model = self.prefs.model_for(&current_cli, &avail_models);
        let current_effort = self.prefs.effort.clone();
        let allow_all = self.prefs.allow_all;

        // Abas das CLIs no cabeçalho (estilo Herdr: somente cards das CLIs com ícones oficiais + botão '+')
        let space_sessions = st.sessions_in_active_space();
        let mut tabs_left = div().flex().items_center().gap_1().flex_1().min_w_0();
        for s in space_sessions {
            let is_act = selected.is_some_and(|cur| cur.info.session_id == s.info.session_id);
            let sid_tab = s.info.session_id.clone();
            let sid_close = s.info.session_id.clone();
            let cli_col = cli_brand_color(&s.info.cli, p.text_primary);
            tabs_left = tabs_left.child(
                div()
                    .id(SharedString::from(format!("tab-{}", s.info.session_id)))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_2p5()
                    .py_1()
                    .rounded(px(7.))
                    .border_1()
                    .cursor_pointer()
                    .when(is_act, |d| d.bg(p.bg_surface_elevated).border_color(p.border_subtle).text_color(p.text_primary))
                    .when(!is_act, |d| {
                        d.border_color(rgba(0x00000000))
                            .text_color(p.text_muted)
                            .hover(move |st| st.bg(p.bg_surface).text_color(p.text_primary))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.borrow_mut().selected_session = Some(sid_tab.clone());
                        this.sync_list_len(true);
                        cx.notify();
                    }))
                    .child(icon(cli_icon_path(&s.info.cli), px(13.), cli_col))
                    .child(div().text_xs().child(cli_display_name(&s.info.cli)))
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{}", s.info.session_id)))
                            .ml_1()
                            .size(px(14.))
                            .rounded(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(move |st| st.bg(p.bg_surface))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = this.cmd.send(BridgeCmd::CloseSession { session_id: sid_close.clone() });
                                this.state.borrow_mut().remove_session(&sid_close);
                                this.sync_list_len(false);
                                cx.notify();
                            }))
                            .child(icon("icons/close.svg", px(10.), p.text_subtle)),
                    ),
            );
        }

        // Botao '+' somente icone no header
        let mut add_btn_wrap = div().relative().flex_none().child(
            div()
                .id("hdr-add-agent")
                .size(px(28.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(p.bg_surface))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.popover = if this.popover == Popover::AddAgent { Popover::None } else { Popover::AddAgent };
                    cx.notify();
                }))
                .child(icon("icons/plus.svg", px(14.), p.text_muted)),
        );

        if self.popover == Popover::AddAgent {
            let mut pop = div()
                .id("pop-add-agent")
                .absolute()
                .top(px(34.))
                .right_0()
                .w(px(195.))
                .p_1()
                .rounded(px(8.))
                .bg(p.bg_surface_elevated)
                .border_1()
                .border_color(p.border_hover)
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(p.text_subtle)
                        .child(self.tr("Abrir na pasta atual", "Open in current folder")),
                );
            for cli in CLIS {
                let c_col = cli_brand_color(cli, p.text_primary);
                pop = pop.child(
                    div()
                        .id(SharedString::from(format!("hdr-cli-{cli}")))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(5.))
                        .text_xs()
                        .text_color(p.text_muted)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let cwd = this.active_cwd();
                            this.popover = Popover::None;
                            this.create_session_with_prefs(cli, cwd);
                            cx.notify();
                        }))
                        .child(icon(cli_icon_path(cli), px(13.), c_col))
                        .child(cli_display_name(cli)),
                );
            }
            add_btn_wrap = add_btn_wrap.child(pop);
        }

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .h(px(44.))
            .px_3()
            .border_b_1()
            .border_color(p.border_subtle)
            .child(tabs_left)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
                    .when(allow_all, |d| {
                        d.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.allow_all_bg)
                                .border_1()
                                .border_color(p.perm_border)
                                .text_xs()
                                .text_color(p.allow_all_text)
                                .child(self.tr("Permitir tudo", "Allow all")),
                        )
                    })
                    .child(add_btn_wrap),
            );

        let pending_perm = selected.and_then(|s| s.info.pending_permission.clone().map(|pm| (s.info.session_id.clone(), pm)));
        let turn_active = selected.is_some_and(|s| s.info.turn_active);
        let active_sid = selected.map(|s| s.info.session_id.clone());
        let has_messages = selected.is_some_and(|s| !s.items.is_empty());

        let state_ref = self.state.clone();
        let stream = if let Some(s) = selected {
            if has_messages {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .justify_center()
                    .px_5()
                    .py_4()
                    .child(
                        div().w_full().max_w(tokens::CHAT_MAX_WIDTH).h_full().child(
                            list(
                                self.list_state.clone(),
                                cx.processor(move |_, idx, _window, cx| {
                                    let item = state_ref.borrow().selected().and_then(|s| s.items.get(idx).cloned());
                                    match item {
                                        Some(it) => render_chat_item(idx, &it, state_ref.clone(), p, cx),
                                        None => div().into_any_element(),
                                    }
                                }),
                            )
                            .size_full(),
                        ),
                    )
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(38.))
                            .rounded(px(10.))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icons/luna.svg", px(18.), p.text_primary)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_primary)
                            .child(format!("{} · {}", cli_display_name(&s.info.cli), s.space_name())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(self.tr("Envie uma instrucao abaixo para comecar.", "Send an instruction below to start.")),
                    )
            }
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icon("icons/luna.svg", px(24.), p.text_muted))
                .child(
                    btn_primary("empty-new-sess", self.tr("+ Escolher pasta e iniciar", "+ Choose folder and start"), p).on_click(
                        cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                            this.open_new_session(None, cx);
                        }),
                    ),
                )
        };

        let mut dock_inner = div().w_full().max_w(tokens::CHAT_MAX_WIDTH).flex().flex_col().gap_2p5();
        if let Some((sid, perm)) = pending_perm {
            let (sid1, sid2, sid3, sid4) = (sid.clone(), sid.clone(), sid.clone(), sid);
            let (pid1, pid2, pid3, pid4) = (perm.id.clone(), perm.id.clone(), perm.id.clone(), perm.id);

            let card = div()
                .flex()
                .flex_col()
                .gap_2p5()
                .p_3()
                .rounded(px(9.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.perm_border)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(div().text_xs().text_color(p.text_primary).child(format!("Permissao · {}", perm.tool)))
                        .child(div().min_w_0().truncate().text_xs().text_color(p.text_muted).child(perm.detail)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(btn_primary("perm-approve", self.tr("Aprovar", "Approve"), p).on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.cmd.send(BridgeCmd::RespondPermission {
                                session_id: sid1.clone(),
                                id: pid1.clone(),
                                decision: Decision::Approve,
                            });
                        })))
                        .child(btn_ghost("perm-session", self.tr("Na sessao", "For session"), false, p).on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.cmd.send(BridgeCmd::RespondPermission {
                                session_id: sid2.clone(),
                                id: pid2.clone(),
                                decision: Decision::ApproveForSession,
                            });
                        })))
                        .child(btn_ghost("perm-deny", self.tr("Negar", "Deny"), true, p).on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.cmd.send(BridgeCmd::RespondPermission {
                                session_id: sid3.clone(),
                                id: pid3.clone(),
                                decision: Decision::Deny,
                            });
                        })))
                        .child(btn_ghost("perm-cancel", self.tr("Cancelar", "Cancel"), false, p).on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.cmd.send(BridgeCmd::RespondPermission {
                                session_id: sid4.clone(),
                                id: pid4.clone(),
                                decision: Decision::Cancel,
                            });
                        }))),
                );
            dock_inner = dock_inner.child(card);
        }

        // Balao de Modelo (scrollavel com todos os modelos descobertos da CLI)
        let mut model_wrap = div().relative().child(
            div()
                .id("btn-model")
                .px_2()
                .py_0p5()
                .rounded(px(6.))
                .bg(p.bg_base)
                .border_1()
                .border_color(if self.popover == Popover::Model { p.border_hover } else { p.border_subtle })
                .text_xs()
                .text_color(p.text_muted)
                .cursor_pointer()
                .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.popover = if this.popover == Popover::Model { Popover::None } else { Popover::Model };
                    cx.notify();
                }))
                .child(format!("{current_model} ▾")),
        );

        if self.popover == Popover::Model {
            let cli_key = current_cli.clone();
            let mut list_col = div().flex().flex_col().gap_0p5().p_1();
            for (mi, m) in avail_models.iter().enumerate() {
                let is_act = *m == current_model;
                let cli_set = cli_key.clone();
                let m_val = m.clone();
                list_col = list_col.child(
                    div()
                        .id(("model-opt", mi))
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_2()
                        .py_1()
                        .rounded(px(5.))
                        .text_xs()
                        .text_color(if is_act { p.text_primary } else { p.text_muted })
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.prefs.set_model_for(&cli_set, m_val.clone());
                            this.prefs.save();
                            this.popover = Popover::None;
                            cx.notify();
                        }))
                        .child(div().flex_1().min_w_0().truncate().child(m.clone()))
                        .child(if is_act { "✓" } else { "" }),
                );
            }
            let pop = div()
                .id("pop-model")
                .absolute()
                .bottom(px(30.))
                .left_0()
                .w(px(250.))
                .rounded(px(8.))
                .bg(p.bg_surface_elevated)
                .border_1()
                .border_color(p.border_hover)
                .flex()
                .flex_col()
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .text_xs()
                        .text_color(p.text_subtle)
                        .child(format!("Modelos · {}", cli_display_name(&current_cli))),
                )
                .child(div().id("pop-model-scroll").max_h(px(210.)).overflow_y_scroll().child(list_col));
            model_wrap = model_wrap.child(pop);
        }

        // Balao de Effort
        let mut effort_wrap = div().relative().child(
            div()
                .id("btn-effort")
                .px_2()
                .py_0p5()
                .rounded(px(6.))
                .bg(p.bg_base)
                .border_1()
                .border_color(if self.popover == Popover::Effort { p.border_hover } else { p.border_subtle })
                .text_xs()
                .text_color(p.text_muted)
                .cursor_pointer()
                .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.popover = if this.popover == Popover::Effort { Popover::None } else { Popover::Effort };
                    cx.notify();
                }))
                .child(format!("Effort: {current_effort} ▾")),
        );

        if self.popover == Popover::Effort {
            let mut pop = div()
                .id("pop-effort")
                .absolute()
                .bottom(px(30.))
                .left_0()
                .w(px(160.))
                .p_1()
                .rounded(px(8.))
                .bg(p.bg_surface_elevated)
                .border_1()
                .border_color(p.border_hover)
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()));
            for e in EFFORTS {
                let is_act = e == current_effort;
                pop = pop.child(
                    div()
                        .id(SharedString::from(format!("effort-opt-{e}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(5.))
                        .text_xs()
                        .text_color(if is_act { p.text_primary } else { p.text_muted })
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.prefs.effort = e.to_string();
                            this.prefs.save();
                            this.popover = Popover::None;
                            cx.notify();
                        }))
                        .child(e)
                        .child(if is_act { "✓" } else { "" }),
                );
            }
            effort_wrap = effort_wrap.child(pop);
        }

        let perm_toggle = div()
            .id("btn-perm-mode")
            .flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_0p5()
            .rounded(px(6.))
            .border_1()
            .when(allow_all, |d| d.bg(p.allow_all_bg).border_color(p.perm_border).text_color(p.allow_all_text))
            .when(!allow_all, |d| d.bg(p.bg_base).border_color(p.border_subtle).text_color(p.text_muted))
            .text_xs()
            .cursor_pointer()
            .hover(move |s| s.border_color(p.border_hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.prefs.allow_all = !this.prefs.allow_all;
                let v = this.prefs.allow_all;
                this.prefs.save();
                if let Some(s) = this.state.borrow_mut().selected_mut() {
                    s.allow_all = v;
                }
                cx.notify();
            }))
            .child(icon("icons/shield.svg", px(12.), if allow_all { p.allow_all_text } else { p.text_muted }))
            .child(if allow_all {
                self.tr("Permitir tudo", "Allow all")
            } else {
                self.tr("Pedir aprovacao", "Ask approval")
            });

        let composer_box = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(10.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(div().flex_1().min_w_0().child(self.composer.clone()))
                    .when(turn_active, |d| {
                        let sid_int = active_sid.clone().unwrap_or_default();
                        d.child(btn_ghost("btn-interrupt", self.tr("Interromper", "Stop"), true, p).on_click(cx.listener(
                            move |this, _, _, _| {
                                let _ = this.cmd.send(BridgeCmd::Interrupt { session_id: sid_int.clone() });
                            },
                        )))
                    })
                    .child(
                        div()
                            .id("btn-send")
                            .flex_none()
                            .size(px(28.))
                            .rounded(px(7.))
                            .bg(p.text_primary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let text = this.composer.read(cx).text();
                                this.composer.update(cx, |inp, cx| inp.set_text("", cx));
                                this.send_prompt(text, cx);
                            }))
                            .child(icon("icons/send.svg", px(14.), p.text_primary_fg)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_1p5()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(div().flex().items_center().gap_1p5().child(model_wrap).child(effort_wrap))
                    .child(perm_toggle),
            );

        dock_inner = dock_inner.child(composer_box);

        let dock = div()
            .flex()
            .justify_center()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(p.border_subtle)
            .bg(p.bg_base)
            .child(dock_inner);

        let mut main = div().flex().flex_col().flex_1().min_w_0().h_full().child(header);
        if let Some(err) = banner_error {
            main = main.child(
                div()
                    .px_4()
                    .py_1p5()
                    .bg(p.bg_surface)
                    .border_b_1()
                    .border_color(p.perm_border)
                    .text_xs()
                    .text_color(p.allow_all_text)
                    .child(err),
            );
        }
        main.child(stream).child(dock)
    }

    fn render_modal(&self, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        match self.modal {
            Modal::None => None,
            Modal::NewSession => {
                let mut pills = div().flex().gap_1p5();
                for cli in CLIS {
                    let active = self.new_cli == cli;
                    let c_col = cli_brand_color(cli, p.text_primary);
                    pills = pills.child(
                        div()
                            .id(SharedString::from(format!("pick-{cli}")))
                            .flex_1()
                            .py_1p5()
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .when(active, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary).text_color(p.text_primary))
                            .when(!active, |d| d.bg(p.bg_base).border_color(p.border_subtle).text_color(p.text_muted))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.new_cli = cli;
                                cx.notify();
                            }))
                            .child(icon(cli_icon_path(cli), px(12.), c_col))
                            .child(cli_display_name(cli)),
                    );
                }

                let card = div()
                    .w(px(460.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_hover)
                    .rounded(px(10.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3p5()
                            .py_3()
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .text_sm()
                            .text_color(p.text_primary)
                            .child(self.tr("Nova sessao", "New session"))
                            .child(btn_ghost("close-new-sess", self.tr("Fechar", "Close"), false, p).on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Modal::None;
                                cx.notify();
                            }))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p_3p5()
                            .child(div().text_xs().text_color(p.text_muted).child(self.tr("CLI do agente", "Agent CLI")))
                            .child(pills)
                            .child(div().text_xs().text_color(p.text_muted).child(self.tr("Pasta do workspace", "Workspace folder")))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(p.bg_base)
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(p.text_primary).child(self.picked_cwd.clone()))
                                    .child(btn_ghost("pick-folder", self.tr("Escolher pasta...", "Choose folder..."), false, p).on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.pick_folder(cx);
                                        },
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .px_3p5()
                            .py_2p5()
                            .border_t_1()
                            .border_color(p.border_subtle)
                            .child(btn_ghost("cancel-new-sess", self.tr("Cancelar", "Cancel"), false, p).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.modal = Modal::None;
                                    cx.notify();
                                },
                            )))
                            .child(btn_primary("start-new-sess", self.tr("Iniciar sessao", "Start session"), p).on_click(cx.listener(
                                |this, _, _, cx| {
                                    let cwd = this.picked_cwd.clone();
                                    let cli = this.new_cli;
                                    this.modal = Modal::None;
                                    this.create_session_with_prefs(cli, cwd);
                                    cx.notify();
                                },
                            ))),
                    );

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::Settings => {
                let is_themes = self.settings_section == SettingsSection::Themes;
                let is_langs = self.settings_section == SettingsSection::Languages;
                let is_dark = self.prefs.theme == ThemeMode::Dark;
                let is_pt = self.prefs.lang == Lang::PtBr;

                let nav = div()
                    .w(px(164.))
                    .flex_none()
                    .h_full()
                    .bg(p.bg_base)
                    .border_r_1()
                    .border_color(p.border_subtle)
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().px_2().py_1().text_xs().text_color(p.text_subtle).child(self.tr("Configuracoes", "Settings")))
                    .child(
                        div()
                            .id("nav-themes")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(is_themes, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .when(!is_themes, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_section = SettingsSection::Themes;
                                cx.notify();
                            }))
                            .child(icon("icons/luna.svg", px(13.), p.text_muted))
                            .child(self.tr("Temas", "Themes")),
                    )
                    .child(
                        div()
                            .id("nav-langs")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(is_langs, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .when(!is_langs, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_section = SettingsSection::Languages;
                                cx.notify();
                            }))
                            .child(icon("icons/globe.svg", px(13.), p.text_muted))
                            .child(self.tr("Idiomas", "Languages")),
                    );

                let section_title = if is_themes { self.tr("Temas", "Themes") } else { self.tr("Idiomas", "Languages") };
                let panel_body = if is_themes {
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(self.tr("Escolha a aparencia do Luna Code.", "Choose the appearance of Luna Code.")),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2p5()
                                .child(
                                    div()
                                        .id("set-theme-dark")
                                        .flex_1()
                                        .p_3()
                                        .rounded(px(8.))
                                        .border_1()
                                        .cursor_pointer()
                                        .when(is_dark, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary))
                                        .when(!is_dark, |d| d.bg(p.bg_base).border_color(p.border_subtle))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs.theme = ThemeMode::Dark;
                                            this.prefs.save();
                                            this.sync_input_theme(cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .h(px(36.))
                                                .mb_2()
                                                .rounded(px(5.))
                                                .bg(rgb(0x000000))
                                                .border_1()
                                                .border_color(rgba(0xFFFFFF20))
                                                .p_1p5()
                                                .flex()
                                                .gap_1()
                                                .child(div().w(px(12.)).h_full().rounded(px(3.)).bg(rgb(0x0A0B0E)))
                                                .child(div().flex_1().h(px(4.)).mt_2().rounded(px(2.)).bg(rgb(0xEEF3F8))),
                                        )
                                        .child(div().text_xs().text_color(p.text_primary).child("Dark AMOLED"))
                                        .child(div().text_xs().text_color(p.text_subtle).child(self.tr("Preto puro e branco gelo", "Pure black & ice white"))),
                                )
                                .child(
                                    div()
                                        .id("set-theme-light")
                                        .flex_1()
                                        .p_3()
                                        .rounded(px(8.))
                                        .border_1()
                                        .cursor_pointer()
                                        .when(!is_dark, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary))
                                        .when(is_dark, |d| d.bg(p.bg_base).border_color(p.border_subtle))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs.theme = ThemeMode::Light;
                                            this.prefs.save();
                                            this.sync_input_theme(cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .h(px(36.))
                                                .mb_2()
                                                .rounded(px(5.))
                                                .bg(rgb(0xF6F8FA))
                                                .border_1()
                                                .border_color(rgba(0x0F172A20))
                                                .p_1p5()
                                                .flex()
                                                .gap_1()
                                                .child(div().w(px(12.)).h_full().rounded(px(3.)).bg(rgb(0xEAEFF4)))
                                                .child(div().flex_1().h(px(4.)).mt_2().rounded(px(2.)).bg(rgb(0x0F172A))),
                                        )
                                        .child(div().text_xs().text_color(p.text_primary).child("Light"))
                                        .child(div().text_xs().text_color(p.text_subtle).child(self.tr("Branco gelo suave", "Soft ice white"))),
                                ),
                        )
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(self.tr("Escolha o idioma exibido na interface.", "Choose the language displayed in the UI.")),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2p5()
                                .child(
                                    div()
                                        .id("set-lang-pt")
                                        .flex_1()
                                        .p_3()
                                        .rounded(px(8.))
                                        .border_1()
                                        .cursor_pointer()
                                        .when(is_pt, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary))
                                        .when(!is_pt, |d| d.bg(p.bg_base).border_color(p.border_subtle))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs.lang = Lang::PtBr;
                                            this.prefs.save();
                                            cx.notify();
                                        }))
                                        .child(div().text_xs().text_color(p.text_primary).child("Portugues (BR)"))
                                        .child(div().text_xs().text_color(p.text_subtle).child("Brasil")),
                                )
                                .child(
                                    div()
                                        .id("set-lang-en")
                                        .flex_1()
                                        .p_3()
                                        .rounded(px(8.))
                                        .border_1()
                                        .cursor_pointer()
                                        .when(!is_pt, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary))
                                        .when(is_pt, |d| d.bg(p.bg_base).border_color(p.border_subtle))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs.lang = Lang::En;
                                            this.prefs.save();
                                            cx.notify();
                                        }))
                                        .child(div().text_xs().text_color(p.text_primary).child("English"))
                                        .child(div().text_xs().text_color(p.text_subtle).child("US / Global")),
                                ),
                        )
                };

                let card = div()
                    .w(px(560.))
                    .h(px(330.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_hover)
                    .rounded(px(12.))
                    .overflow_hidden()
                    .flex()
                    .child(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(44.))
                                    .px_4()
                                    .border_b_1()
                                    .border_color(p.border_subtle)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_sm().text_color(p.text_primary).child(section_title))
                                    .child(
                                        div()
                                            .id("close-settings")
                                            .size(px(24.))
                                            .rounded(px(5.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(p.bg_surface_elevated))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.modal = Modal::None;
                                                cx.notify();
                                            }))
                                            .child(icon("icons/close.svg", px(13.), p.text_muted)),
                                    ),
                            )
                            .child(panel_body),
                    );

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::Rename => {
                let card = div()
                    .w(px(380.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_hover)
                    .rounded(px(10.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_3p5()
                            .py_3()
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .text_sm()
                            .text_color(p.text_primary)
                            .child(self.tr("Renomear sessao", "Rename session")),
                    )
                    .child(
                        div().p_3p5().child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(6.))
                                .bg(p.bg_base)
                                .border_1()
                                .border_color(p.border_subtle)
                                .child(self.rename_input.clone()),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .px_3p5()
                            .py_2p5()
                            .border_t_1()
                            .border_color(p.border_subtle)
                            .child(btn_ghost("cancel-ren", self.tr("Cancelar", "Cancel"), false, p).on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Modal::None;
                                cx.notify();
                            })))
                            .child(btn_primary("save-ren", self.tr("Salvar", "Save"), p).on_click(cx.listener(|this, _, _, cx| {
                                let name = this.rename_input.read(cx).text();
                                this.commit_rename(name, cx);
                            }))),
                    );

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::Search => {
                let q = self.search_input.read(cx).text();
                let hits: Vec<(String, String, String)> = {
                    let st = self.state.borrow();
                    st.search_hits(&q)
                        .into_iter()
                        .map(|(s, label)| (s.info.session_id.clone(), label, s.info.cli.clone()))
                        .collect()
                };
                let mut list_box = div().flex().flex_col().gap_1().p_1p5().max_h(px(260.)).overflow_y_hidden();
                for (sid, label, cli) in hits {
                    let c_col = cli_brand_color(&cli, p.text_primary);
                    list_box = list_box.child(
                        div()
                            .id(SharedString::from(format!("hit-{sid}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2p5()
                            .py_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(p.text_muted)
                            .hover(move |s| s.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.borrow_mut().selected_session = Some(sid.clone());
                                this.modal = Modal::None;
                                this.sync_list_len(true);
                                cx.notify();
                            }))
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .child(icon(cli_icon_path(&cli), px(12.), c_col)),
                    );
                }

                let card = div()
                    .w(px(420.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_hover)
                    .rounded(px(10.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3p5()
                            .py_2p5()
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                            .child(btn_ghost("close-search", "ESC", false, p).on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Modal::None;
                                cx.notify();
                            }))),
                    )
                    .child(list_box);

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
        }
    }
}

fn main() {
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let cmd = spawn_bridge(ui_tx);

    Application::new().with_assets(LunaAssets).run(move |cx: &mut App| {
        text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("ctrl-k", OpenSearch, Some("LunaApp")),
            KeyBinding::new("ctrl-b", ToggleSidebar, Some("LunaApp")),
            KeyBinding::new("escape", CloseModal, Some("LunaApp")),
        ]);
        let bounds = Bounds::centered(None, size(px(1040.), px(720.)), cx);
        let ui_rx = ui_rx.clone();
        let cmd = cmd.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Luna Code".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| LunaApp::new(cx, cmd, ui_rx)),
        )
        .unwrap();
        cx.activate(true);
    });
}
