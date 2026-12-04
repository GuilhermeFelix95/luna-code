//! `luna-app`: interface grafica (GPUI) do Luna Code. Cliente do daemon via `luna_ipc::Client`.
//! Especificacao visual: `specs/ui/design.md` e `specs/ui/tokens.md`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod bridge;
mod changes;
mod chat_scroll;
mod command_card;
mod command_card_view;
mod computer_overlay;
mod diff_view;
mod file_editor;
mod files;
mod git_actions;
mod git_commit_footer;
mod git_discard_copy;
mod git_discard_modal;
mod git_ops;
mod git_panel;
mod git_row;
mod git_rows;
mod git_selection;
mod git_view;
mod icons;
mod layout_responsivo;
mod markdown;
mod models;
mod notify;
mod notify_app;
mod notify_settings;
mod plugins_settings;
mod prefs;
mod question_card;
mod quotas;
mod right_sidebar;
mod selectable_text;
mod slash_menu;
mod slash_menu_view;
mod state;
mod syntax;
mod tab_beam;
mod terminal;
mod text_clip;
mod text_input;
mod text_layout;
mod text_lines;
mod tokens;
mod updater;
mod visuals;

use anim::SlideAnim;
use bridge::{spawn_bridge, BridgeCmd, BridgeMsg, CLIS};
use chat_scroll::{ancorar_no_fim, plano_de_insercao, SeguirFim};
use file_editor::FileEditorState;
use files::FilesState;
use git_actions::ModoCommit;
use git_ops::DiffJob;
use git_panel::{GitState, RefreshJob};
use git_view::GitUi;
use gpui::{
    actions, div, list, prelude::*, px, rgb, rgba, size, App, Application, AsyncApp, Bounds, Context, Entity, FocusHandle,
    Focusable, KeyBinding, ListAlignment, ListState, PathPromptOptions, ScrollHandle, SharedString, TitlebarOptions, WeakEntity,
    Window,
    WindowBounds, WindowOptions,
};
use icons::{cli_badge, cli_brand_color, cli_display_name, icon, LunaAssets};
use layout_responsivo::{clamp_right_width, is_narrow, largura_janela, rail_initials, right_panel_max};
use luna_protocol::{
    api::{ModelInfo, QuestionRespondOutcome, SessionState},
    CommandInfo, Decision,
};
use models::{CliErrorInfo, ModelsState};
use prefs::{Lang, UserPrefs};
use question_card::{chave_da_pergunta, QuestionItem, QuestionStates};
use quotas::{age_label, merge_quotas, CliQuota};
use right_sidebar::RightTab;
use state::{AberturaPasta, AppState, CacheBusca, ChatItem, ItemKind, SessionView};
use terminal::TerminalState;
use text_clip::{uma_linha, UmaLinha};
use updater::{CliUpdateInfo, UpdateStatus};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};
use slash_menu::EstadoSlash;
use text_input::{BlankChanged, NavEvent, SubmitEvent, TextChanged, TextInput};
use tokens::{sombra_card, Palette, ThemeMode};
use tokio::sync::mpsc::UnboundedSender;

actions!(luna_app, [OpenSearch, CloseModal, ToggleSidebar, SaveFile, CopySelection]);

#[derive(Clone, PartialEq, Eq)]
enum Modal {
    None,
    NewSession,
    Search,
    Settings,
    Rename,
    ConfirmCloseWorkspace(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsSection {
    Themes,
    Languages,
    Notifications,
    ComputerUse,
    Plugins,
    Updates,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Popover {
    None,
    Model,
    Effort,
    Context,
    Quotas,
    Plugins,
    Transfer,
}

/// Intervalo da atualização silenciosa das cotas (`ui/design.md` P14).
const QUOTAS_INTERVAL: Duration = Duration::from_secs(5 * 60);

struct LunaApp {
    state: Rc<RefCell<AppState>>,
    prefs: UserPrefs,
    models: HashMap<String, ModelsState>,
    requested_models: HashSet<String>,
    list_state: ListState,
    /// Auto scroll: `true` enquanto o chat acompanha o fim (ver `chat_scroll`).
    seguir_fim: Rc<RefCell<SeguirFim>>,
    composer: Entity<TextInput>,
    /// Menu «/» e card de comando (P9, P10): estado e rolagem da lista do menu.
    slash: EstadoSlash,
    slash_scroll: ScrollHandle,
    search_input: Entity<TextInput>,
    /// Resultado do Ctrl+K entre frames (ver `CacheBusca`). `RefCell`: o render é `&self`.
    search_cache: RefCell<CacheBusca>,
    rename_input: Entity<TextInput>,
    git_commit_input: Entity<TextInput>,
    term_focus: FocusHandle,
    editor_line_input: Entity<TextInput>,
    question_other_input: Entity<TextInput>,
    /// Sessão cujo texto de "Outro..." está no campo `question_other_input`.
    question_input_sid: Option<String>,
    question_states: RefCell<QuestionStates>,
    question_other_anim: RefCell<SlideAnim>,
    rename_target: Option<String>,
    modal: Modal,
    settings_section: SettingsSection,
    /// Notificações (P13): anti-replay, coalescência e o evento escolhido no Testar.
    notificador: notify::Notificador,
    teste_evento: notify::NotifyEvent,
    /// Resultado do último Testar (`None` antes do teste ou na combinação sem texto aprovado).
    teste_resultado: Option<&'static str>,
    popover: Popover,
    right_tab: Option<RightTab>,
    right_last_tab: Option<RightTab>,
    right_drag: Option<(f32, f32)>,
    left_anim: SlideAnim,
    right_anim: SlideAnim,
    files_state: FilesState,
    git_state: GitState,
    git_ui: GitUi,
    term_state: TerminalState,
    file_editor: FileEditorState,
    expanded_changes: HashSet<String>,
    changes_card_expanded: Option<bool>,
    expanded_tool_groups: HashSet<String>,
    copied_msg: Rc<RefCell<Option<(String, Instant)>>>,
    text_selection: Rc<RefCell<selectable_text::TextSelection>>,
    visual_cache: Rc<RefCell<visuals::VisualPreviewCache>>,
    quotas: Vec<CliQuota>,
    quotas_loading: bool,
    /// Último momento em que todas as CLIs foram consultadas sem falha (base de "atualizado há").
    quotas_updated_at: Option<Instant>,
    /// Última atualização teve falha em alguma CLI (o valor antigo foi mantido).
    quotas_failed: bool,
    new_cli: &'static str,
    new_session_error: Option<CliErrorInfo>,
    creating_session: bool,
    transfer_cli: &'static str,
    transfer_model: Option<String>,
    transfer_effort: Option<String>,
    transfer_note_input: Entity<TextInput>,
    transfer_busy: bool,
    /// Seletor de pasta e abertura pendente (um pedido por vez).
    abertura: AberturaPasta,
    cmd: UnboundedSender<BridgeCmd>,
    focus: FocusHandle,
    beam_epoch: std::time::Instant,
    computer_overlay: computer_overlay::OverlayController,
    update_status: UpdateStatus,
    cli_updates: Vec<CliUpdateInfo>,
    cli_checking: bool,
    plugins: Vec<luna_protocol::plugins::PluginInfo>,
    plugin_logs: Vec<luna_protocol::plugins::PluginLogEntry>,
    plugin_source_input: Entity<TextInput>,
    plugin_busy: bool,
    plugin_status: Option<(bool, String)>,
    plugin_toast: Option<(String, String, String, std::time::Instant)>,
}

impl LunaApp {
    fn new(cx: &mut Context<Self>, cmd: UnboundedSender<BridgeCmd>, ui_rx: async_channel::Receiver<BridgeMsg>) -> Self {
        let prefs = UserPrefs::load();
        let state = Rc::new(RefCell::new(AppState::default()));
        let list_state = ListState::new(0, ListAlignment::Bottom, px(400.));
        let seguir_fim = Rc::new(RefCell::new(SeguirFim::new()));
        let seguir = seguir_fim.clone();
        list_state.set_scroll_handler(move |ev, _, _| seguir.borrow_mut().ao_rolar(ev));

        let models = HashMap::new();
        let requested_models = HashSet::new();

        let text_col = if prefs.theme == ThemeMode::Light { 0x0F172A } else { 0xEEF3F8 };
        let composer = cx.new(|cx| {
            let mut t = TextInput::new_multiline(cx, "Enviar instrucao... (Enter envia)", 8);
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
        let git_commit_input = cx.new(|cx| {
            // Mensagem do commit (P11): Enter quebra linha; Ctrl+Enter commita.
            let mut t = TextInput::new_multiline_enter_newline(cx, "Mensagem do commit", 5);
            t.set_text_color(text_col, cx);
            t
        });
        let editor_line_input = cx.new(|cx| {
            let mut t = TextInput::new(cx, "");
            t.set_text_color(text_col, cx);
            t
        });
        let question_other_input = cx.new(|cx| {
            let mut t = TextInput::new(cx, "Escreva sua resposta...");
            t.set_text_color(text_col, cx);
            t
        });
        let plugin_source_input = cx.new(|cx| TextInput::new(cx, "owner/repo, URL git ou caminho local..."));
        let transfer_note_input = cx.new(|cx| {
            let mut t = TextInput::new(cx, "Instrução opcional para o próximo agente...");
            t.set_text_color(text_col, cx);
            t
        });

        cx.subscribe(&composer, |this: &mut LunaApp, _, _: &SubmitEvent, cx| {
            this.send_composer(cx);
        })
        .detach();

        // Enviar fica habilitado so com texto: o dock precisa redesenhar ao esvaziar/preencher.
        cx.subscribe(&composer, |_: &mut LunaApp, _, _: &BlankChanged, cx| {
            cx.notify();
        })
        .detach();

        // Menu «/» (P9): cada edição reabre o menu se o Esc o fechou e atualiza o modo do campo.
        cx.subscribe(&composer, |this: &mut LunaApp, _, _: &TextChanged, cx| {
            this.slash.ao_mudar_texto();
            this.sincroniza_slash(cx);
            cx.notify();
        })
        .detach();

        // Setas, Enter e Tab com o menu aberto chegam aqui, não ao campo.
        cx.subscribe(&composer, |this: &mut LunaApp, _, ev: &NavEvent, cx| {
            this.nav_slash(ev.0, cx);
        })
        .detach();

        cx.subscribe(&rename_input, |this: &mut LunaApp, _, ev: &SubmitEvent, cx| {
            this.commit_rename(ev.0.clone(), cx);
        })
        .detach();

        cx.subscribe(&editor_line_input, |this: &mut LunaApp, _, ev: &SubmitEvent, cx| {
            this.submit_editor_line(ev.0.clone(), None, cx);
        })
        .detach();

        // Ctrl+Enter na mensagem do commit (P11).
        cx.subscribe(&git_commit_input, |this: &mut LunaApp, _, _: &SubmitEvent, cx| {
            this.commit_op(cx, ModoCommit::Commit);
        })
        .detach();

        // Enter no campo "Outro..." da pergunta avança/envia sem perder o texto digitado.
        cx.subscribe(&question_other_input, |this: &mut LunaApp, _, ev: &SubmitEvent, cx| {
            this.submit_question_other(ev.0.clone(), cx);
        })
        .detach();
        cx.subscribe(&question_other_input, |_: &mut LunaApp, _, _: &BlankChanged, cx| {
            cx.notify();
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

        // Pré-carga das cotas ao abrir o app e atualização silenciosa a cada QUOTAS_INTERVAL.
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| loop {
            if this.update(cx, |app, cx| app.refresh_quotas(cx)).is_err() {
                break;
            }
            cx.background_executor().timer(QUOTAS_INTERVAL).await;
        })
        .detach();

        let git_ui = GitUi::new(cx);
        git_ui.branch_input.update(cx, |t, cx| t.set_text_color(text_col, cx));
        cx.subscribe(&git_ui.branch_input, |_: &mut LunaApp, _, _: &TextChanged, cx| {
            cx.notify();
        })
        .detach();
        cx.subscribe(&git_ui.branch_input, |this: &mut LunaApp, _, ev: &SubmitEvent, cx| {
            let name = ev.0.trim().to_string();
            if name.is_empty() || name.chars().any(char::is_whitespace) {
                return;
            }
            let exists = this.git_ui.branches.iter().any(|b| b == &name);
            this.switch_or_create_branch(name, !exists, cx);
        })
        .detach();
        cx.subscribe(&transfer_note_input, |this: &mut LunaApp, _, _: &SubmitEvent, cx| {
            this.confirm_transfer(cx);
        })
        .detach();

        let left_init = if prefs.sidebar_rail { 44.0 } else { 204.0 };
        let mut app = Self {
            state,
            prefs,
            models,
            requested_models,
            list_state,
            seguir_fim,
            composer,
            slash: EstadoSlash::default(),
            slash_scroll: ScrollHandle::new(),
            search_input,
            search_cache: RefCell::new(CacheBusca::default()),
            rename_input,
            git_commit_input,
            term_focus: cx.focus_handle(),
            editor_line_input,
            question_other_input,
            question_input_sid: None,
            question_states: RefCell::new(QuestionStates::default()),
            question_other_anim: RefCell::new(SlideAnim::new(0.0)),
            rename_target: None,
            modal: Modal::None,
            settings_section: SettingsSection::Themes,
            notificador: notify::Notificador::default(),
            teste_evento: notify::EVENTOS[0],
            teste_resultado: None,
            popover: Popover::None,
            right_tab: None,
            right_last_tab: None,
            right_drag: None,
            left_anim: SlideAnim::new(left_init),
            right_anim: SlideAnim::new(0.0),
            files_state: FilesState::default(),
            git_state: GitState::default(),
            git_ui,
            term_state: TerminalState::default(),
            file_editor: FileEditorState::default(),
            expanded_changes: HashSet::new(),
            changes_card_expanded: None,
            expanded_tool_groups: HashSet::new(),
            copied_msg: Rc::new(RefCell::new(None)),
            text_selection: Rc::new(RefCell::new(selectable_text::TextSelection::default())),
            visual_cache: Rc::new(RefCell::new(visuals::VisualPreviewCache::default())),
            quotas: Vec::new(),
            quotas_loading: false,
            quotas_updated_at: None,
            quotas_failed: false,
            new_cli: "claude",
            new_session_error: None,
            creating_session: false,
            transfer_cli: "codex",
            transfer_model: None,
            transfer_effort: None,
            transfer_note_input,
            transfer_busy: false,
            abertura: AberturaPasta::default(),
            cmd,
            focus: cx.focus_handle(),
            beam_epoch: std::time::Instant::now(),
            computer_overlay: computer_overlay::OverlayController::new(),
            update_status: UpdateStatus::Idle,
            cli_updates: Vec::new(),
            cli_checking: false,
            plugins: Vec::new(),
            plugin_logs: Vec::new(),
            plugin_source_input,
            plugin_busy: false,
            plugin_status: None,
            plugin_toast: None,
        };
        app.check_for_updates(cx);
        app.check_cli_updates(cx);
        app
    }

    pub(crate) fn active_workspace_path(&self) -> Option<String> {
        self.state.borrow().active_workspace().map(|w| w.info.path.clone())
    }

    fn handle_plugin_output(&mut self, notif: luna_protocol::plugins::PluginOutputNotification, cx: &mut Context<Self>) {
        if let Some(ref toast) = notif.output.toast {
            let title = if toast.title.is_empty() { notif.plugin_name.clone() } else { toast.title.clone() };
            if self.prefs.notify_toast {
                let _ = notify::toast::mostra(&title, &toast.body);
            }
            self.plugin_toast = Some((title, toast.body.clone(), toast.level.clone(), std::time::Instant::now()));
        }
        if let Some(ref vis) = notif.output.visual {
            let dir = std::env::temp_dir().join("luna-plugin-visuals");
            let _ = std::fs::create_dir_all(&dir);
            let ext = if vis.kind.eq_ignore_ascii_case("markdown") { "md" } else { "html" };
            let file = dir.join(format!("{}.{ext}", notif.plugin_id));
            if std::fs::write(&file, &vis.content).is_ok() {
                visuals::open_in_browser(&file);
            }
        }
        if let Some(ref term_cmd) = notif.output.open_terminal
            && let Some((program, args)) = term_cmd.command.split_first()
        {
            let cwd = term_cmd
                .cwd
                .as_deref()
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| self.terminal_cwd());
            self.open_plugin_in_terminal(&cwd, program, args, &[], cx);
        }
        cx.notify();
    }

    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_status, UpdateStatus::Checking | UpdateStatus::Downloading { .. }) {
            return;
        }
        self.update_status = UpdateStatus::Checking;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            let res = cx
                .background_executor()
                .spawn(async { updater::check_latest_release() })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.update_status = match res {
                    Ok(info) => {
                        if updater::is_newer_version(updater::current_version(), &info.version) {
                            UpdateStatus::Available(info)
                        } else {
                            UpdateStatus::UpToDate { latest: info.version }
                        }
                    }
                    Err(e) => UpdateStatus::Error(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn install_available_update(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Available(info) = self.update_status.clone() else {
            return;
        };
        self.update_status = UpdateStatus::Downloading { version: info.version.clone() };
        cx.notify();
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            let info_dl = info.clone();
            let res = cx
                .background_executor()
                .spawn(async move { updater::download_and_launch_update(&info_dl) })
                .await;
            let _ = this.update(cx, |app, cx| {
                match res {
                    Ok(()) => {
                        if info.installer_url.is_some() {
                            cx.quit();
                        } else {
                            app.update_status = UpdateStatus::Available(info);
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        app.update_status = UpdateStatus::Error(e);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn check_cli_updates(&mut self, cx: &mut Context<Self>) {
        if self.cli_checking {
            return;
        }
        self.cli_checking = true;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            let list = cx.background_executor().spawn(async { updater::check_all_clis() }).await;
            let _ = this.update(cx, |app, cx| {
                app.cli_updates = list;
                app.cli_checking = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn update_single_cli(&mut self, cli: &'static str, cx: &mut Context<Self>) {
        if let Some(entry) = self.cli_updates.iter_mut().find(|c| c.cli == cli) {
            if entry.updating {
                return;
            }
            entry.updating = true;
            entry.message = None;
            cx.notify();
        }
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            let res = cx.background_executor().spawn(async move { updater::update_cli(cli) }).await;
            let _ = this.update(cx, |app, cx| {
                let ok_msg = app.tr("Atualizada com sucesso", "Updated successfully").to_string();
                if let Some(entry) = app.cli_updates.iter_mut().find(|c| c.cli == cli) {
                    entry.updating = false;
                    match res {
                        Ok(new_ver) => {
                            if let Some(v) = new_ver {
                                entry.installed_version = Some(v);
                            }
                            entry.update_available = false;
                            entry.message = Some(ok_msg);
                        }
                        Err(e) => {
                            entry.message = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
        self.git_commit_input.update(cx, |t, cx| t.set_text_color(col, cx));
        self.editor_line_input.update(cx, |t, cx| t.set_text_color(col, cx));
        self.question_other_input.update(cx, |t, cx| t.set_text_color(col, cx));
        self.git_ui.branch_input.update(cx, |t, cx| t.set_text_color(col, cx));
        self.transfer_note_input.update(cx, |t, cx| t.set_text_color(col, cx));
    }

    fn models_state(&self, cli: &str) -> &ModelsState {
        self.models.get(cli).unwrap_or(&ModelsState::Loading)
    }

    fn ensure_models(&mut self, cli: &str) {
        if self.requested_models.insert(cli.to_string()) {
            self.models.entry(cli.to_string()).or_insert(ModelsState::Loading);
            let _ = self.cmd.send(BridgeCmd::LoadModels {
                cli: cli.to_string(),
                refresh: false,
            });
        }
    }

    /// Abre o balão com o último valor (a pré-carga mantém os dados atuais).
    fn toggle_quotas_popover(&mut self, cx: &mut Context<Self>) {
        self.popover = if self.popover == Popover::Quotas { Popover::None } else { Popover::Quotas };
        cx.notify();
    }

    /// Atualização silenciosa: nunca limpa o último valor (ver `merge_quotas`).
    fn refresh_quotas(&mut self, cx: &mut Context<Self>) {
        if self.quotas_loading {
            return;
        }
        self.quotas_loading = true;
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            // Pânico na consulta vira `None` (falha), nunca deixa o balão preso em "carregando".
            let resultado = std::panic::catch_unwind(quotas::fetch_all_quotas).ok();
            let _ = tx.send_blocking(resultado);
        });
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            // `None` também quando a thread encerra sem enviar (erro do recv).
            let resultado = rx.recv().await.ok().flatten();
            let _ = this.update(cx, |app, cx| app.aplica_cotas(resultado, cx));
        })
        .detach();
        cx.notify();
    }

    fn aplica_cotas(&mut self, resultado: Option<Vec<CliQuota>>, cx: &mut Context<Self>) {
        self.quotas_loading = false;
        match resultado {
            Some(novo) => {
                let (merged, falha) = merge_quotas(&self.quotas, novo);
                self.quotas = merged;
                self.quotas_failed = falha;
                if !falha {
                    self.quotas_updated_at = Some(Instant::now());
                }
            }
            None => self.quotas_failed = true,
        }
        cx.notify();
    }

    /// Roda `trabalho` numa thread de fundo e entrega o resultado a `aplica` na UI. Pânico vira `Err`.
    pub(crate) fn spawn_bg<T: Send + 'static>(
        cx: &mut Context<Self>,
        trabalho: impl FnOnce() -> T + Send + 'static,
        aplica: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(trabalho))
                .map_err(|_| "falha interna ao ler o Git".to_string());
            let _ = tx.send_blocking(r);
        });
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            let r = rx.recv().await.unwrap_or_else(|_| Err("falha interna ao ler o Git".to_string()));
            let _ = this.update(cx, |app, cx| aplica(app, r, cx));
        })
        .detach();
    }

    /// Atualiza o painel Git em segundo plano. Leituras concorrentes são coalescidas (ver `GitState`).
    pub(crate) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let job = self.git_state.begin_refresh();
        self.inicia_refresh_git(job, cx);
    }

    fn inicia_refresh_git(&mut self, job: Option<RefreshJob>, cx: &mut Context<Self>) {
        let Some(job) = job else { return };
        let root = job.root.clone();
        Self::spawn_bg(cx, move || job.run(), move |app, res, cx| {
            let proximo = app.git_state.finish_refresh(&root, res.and_then(|r| r));
            app.inicia_refresh_git(proximo, cx);
            app.pede_diffs_git(cx);
            cx.notify();
        });
    }

    /// Diffs que o painel e o cartão do chat precisam após uma leitura (seleção e blocos expandidos).
    fn pede_diffs_git(&mut self, cx: &mut Context<Self>) {
        for job in self.git_state.diff_jobs_apos_refresh(&self.expanded_changes) {
            self.inicia_diff_git(job, cx);
        }
    }

    /// Carrega um diff em segundo plano e aplica no estado do Git (ignorado se o alvo mudou).
    pub(crate) fn inicia_diff_git(&mut self, job: DiffJob, cx: &mut Context<Self>) {
        let aplicar = job.clone();
        Self::spawn_bg(cx, move || job.run(), move |app, res, cx| {
            if let Ok(lines) = res {
                app.git_state.apply_diff(&aplicar, lines);
            }
            cx.notify();
        });
    }

    fn send_prompt(&mut self, raw: String, cx: &mut Context<Self>) {
        let text = raw.trim().to_string();
        if text.is_empty() {
            return;
        }
        let queued_or_sid = {
            let mut st = self.state.borrow_mut();
            let Some(s) = st.selected_mut() else { return };
            if s.is_inactive() || s.resuming {
                return;
            }
            if s.info.turn_active {
                s.enqueue_prompt(text.clone());
                None
            } else {
                s.push_user(text.clone());
                s.info.turn_active = true;
                s.info.status = Some(luna_protocol::State::Working);
                Some(s.info.session_id.clone())
            }
        };
        if let Some(sid) = queued_or_sid {
            let _ = self.cmd.send(BridgeCmd::Prompt { session_id: sid, text });
            self.sync_list_len(true);
        }
        cx.notify();
    }

    /// Envia o texto do composer (Enter ou botao Enviar). Sem texto nem card, ou com a sessao
    /// inativa, nao faz nada e o texto permanece no campo. Com card, envia `/nome args` (P10).
    fn send_composer(&mut self, cx: &mut Context<Self>) {
        if !self.composer_enabled() {
            return;
        }
        let args = self.composer.read(cx).text();
        let card = self.slash.card.clone();
        if !slash_menu::pode_enviar(card.as_deref(), &args) {
            return;
        }
        let texto = slash_menu::monta_prompt(card.as_deref(), &args);
        self.slash.card = None;
        self.composer.update(cx, |inp, cx| inp.set_text("", cx));
        if let Some(acao) = slash_menu::resolver_acao_local(&texto) {
            let Some(sid) = self.state.borrow().selected_session_id().map(str::to_string) else {
                return;
            };
            match acao {
                slash_menu::AcaoLocal::Clear => {
                    let _ = self.cmd.send(BridgeCmd::ClearSession { session_id: sid });
                }
                slash_menu::AcaoLocal::CloseTab => {
                    let _ = self.cmd.send(BridgeCmd::CloseSession { session_id: sid });
                }
                slash_menu::AcaoLocal::OpenModelPicker => {
                    self.popover = Popover::Model;
                    cx.notify();
                }
                slash_menu::AcaoLocal::SetModel(model) => {
                    let _ = self.cmd.send(BridgeCmd::SetModel { session_id: sid, model, effort: None });
                }
            }
            return;
        }
        if let Some(plugin_cmd) = self.match_plugin_slash_command(&texto) {
            let ws_path = self.active_workspace_path();
            let _ = self.cmd.send(BridgeCmd::RunPluginCommand {
                id: plugin_cmd.0,
                command_name: plugin_cmd.1,
                workspace_path: ws_path,
                args: plugin_cmd.2,
            });
            return;
        }
        self.send_prompt(texto, cx);
    }

    /// Ha sessao selecionada, ativa e fora de retomada: o composer aceita envio.
    fn composer_enabled(&self) -> bool {
        self.state
            .borrow()
            .selected()
            .is_some_and(|s| !s.is_inactive() && !s.resuming)
    }

    fn dispatch_next_queued(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let next_text = {
            let mut st = self.state.borrow_mut();
            let Some(s) = st.sessions.get_mut(session_id) else {
                return;
            };
            if s.info.turn_active || s.is_inactive() {
                return;
            }
            let Some(txt) = s.take_next_queued() else {
                return;
            };
            s.push_user(txt.clone());
            txt
        };
        let _ = self.cmd.send(BridgeCmd::Prompt {
            session_id: session_id.to_string(),
            text: next_text,
        });
        self.sincroniza_itens();
        cx.notify();
    }

    fn open_folder_picker(&mut self, cx: &mut Context<Self>) {
        if !self.abertura.abrir_seletor() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.tr("Abrir pasta", "Open folder").into()),
        });
        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
            let escolhida = match rx.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = this.update(cx, |app, cx| {
                app.abertura.seletor_fechou(escolhida.is_some());
                if let Some(dir) = escolhida {
                    let path = dir.display().to_string();
                    let _ = app.cmd.send(BridgeCmd::OpenWorkspace { path });
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn resume_workspace_sessions(&mut self, workspace_id: &str) {
        let to_resume: Vec<(String, String, String, String)> = {
            let mut st = self.state.borrow_mut();
            let Some(ws) = st.workspaces.iter().find(|w| w.info.workspace_id == workspace_id) else {
                return;
            };
            let sids = ws.session_ids.clone();
            let mut out = Vec::new();
            for sid in sids {
                if let Some(s) = st.sessions.get_mut(&sid)
                    && s.info.state == SessionState::Inactive
                    && !s.resuming
                {
                    s.resuming = true;
                    s.resume_error = None;
                    out.push((
                        s.info.session_id.clone(),
                        s.info.cli.clone(),
                        s.info.cwd.clone(),
                        s.info.session_ref.clone(),
                    ));
                }
            }
            out
        };
        for (session_id, cli, cwd, session_ref) in to_resume {
            let _ = self.cmd.send(BridgeCmd::ResumeSession { session_id, cli, cwd, session_ref });
        }
    }

    /// Clique do usuario num projeto: abre o modal "Nova sessao" se o projeto nao tiver sessoes.
    fn select_workspace_pelo_usuario(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        let abre_modal = self.state.borrow().deve_abrir_modal_nova_sessao(&workspace_id, true);
        self.select_workspace(workspace_id, cx);
        if abre_modal {
            self.open_new_session(cx);
        }
    }

    fn select_workspace(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        {
            let mut st = self.state.borrow_mut();
            st.active_workspace_id = Some(workspace_id.clone());
        }
        let _ = self.cmd.send(BridgeCmd::SelectWorkspace { workspace_id: workspace_id.clone() });
        self.resume_workspace_sessions(&workspace_id);
        self.sync_list_len(true);
        self.sync_question_input(cx);
        cx.notify();
    }

    fn request_close_workspace(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        let needs_confirm = self.state.borrow().workspace_has_pending_work(&workspace_id);
        if needs_confirm {
            self.modal = Modal::ConfirmCloseWorkspace(workspace_id);
            cx.notify();
        } else {
            self.confirm_close_workspace(workspace_id, cx);
        }
    }

    fn confirm_close_workspace(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        self.state.borrow_mut().remove_workspace(&workspace_id);
        let _ = self.cmd.send(BridgeCmd::CloseWorkspace { workspace_id });
        let next_active = self.state.borrow().active_workspace_id.clone();
        if let Some(new_active) = next_active {
            let _ = self.cmd.send(BridgeCmd::SelectWorkspace { workspace_id: new_active.clone() });
            self.resume_workspace_sessions(&new_active);
        }
        self.modal = Modal::None;
        self.sync_list_len(false);
        self.sync_question_input(cx);
        cx.notify();
    }

    fn commit_rename(&mut self, raw: String, cx: &mut Context<Self>) {
        if let Some(sid) = self.rename_target.take()
            && let Some(trimmed) = self.state.borrow_mut().rename_session(&sid, raw)
        {
            let _ = self.cmd.send(BridgeCmd::RenameSession { session_id: sid, title: trimmed });
        }
        self.modal = Modal::None;
        cx.notify();
    }

    fn sync_list_len(&mut self, scroll_bottom: bool) {
        let len = self.state.borrow().selected().map(|s| s.items.len()).unwrap_or(0);
        self.list_state.reset(len);
        // `reset` deixa a lista no fim: o auto scroll volta a acompanhar.
        self.seguir_fim.borrow_mut().ao_reposicionar();
        if scroll_bottom && len > 0 {
            ancorar_no_fim(&self.list_state);
        }
    }

    /// Acrescenta a lista so os itens novos da sessao exibida (sem resetar a rolagem) e,
    /// se o chat estiver seguindo o fim, mantem a lista ancorada nele.
    fn sincroniza_itens(&mut self) {
        let total = self.state.borrow().selected().map_or(0, |s| s.items.len());
        let atual = self.list_state.item_count();
        if let Some(faixa) = plano_de_insercao(atual, total) {
            self.list_state.splice(faixa.start..faixa.start, faixa.len());
        }
        if self.seguir_fim.borrow().deve_ancorar(total) {
            ancorar_no_fim(&self.list_state);
        }
    }

    fn on_bridge(&mut self, msg: BridgeMsg, cx: &mut Context<Self>) {
        self.search_cache.get_mut().invalida();
        self.registra_snapshots(&msg);
        self.aplica_mensagem(msg, cx);
        self.sync_question_input(cx);
    }

    fn aplica_mensagem(&mut self, msg: BridgeMsg, cx: &mut Context<Self>) {
        match msg {
            BridgeMsg::Connected {
                daemon_version,
                workspaces,
                active_workspace_id,
                sessions,
            } => {
                let (active_wid, clis) = {
                    let mut st = self.state.borrow_mut();
                    st.daemon_version = Some(daemon_version);
                    st.banner_error = None;
                    let clis: Vec<String> = sessions.iter().map(|s| s.cli.clone()).collect();
                    st.sync_snapshot(workspaces, active_workspace_id, sessions);
                    (st.active_workspace_id.clone(), clis)
                };
                for cli in clis {
                    self.requested_models.insert(cli.clone());
                    self.models.entry(cli).or_insert(ModelsState::Loading);
                }
                if let Some(wid) = active_wid {
                    self.resume_workspace_sessions(&wid);
                }
                let _ = self.cmd.send(BridgeCmd::ListPlugins);
                let _ = self.cmd.send(BridgeCmd::LoadPluginLogs { id: None });
                self.sync_right_workspace(cx);
                self.sync_list_len(true);
                cx.notify();
            }
            BridgeMsg::ModelsLoaded { cli, result } => {
                let next = match result {
                    Ok(list) => ModelsState::Ready(list),
                    Err(e) => ModelsState::Error(e),
                };
                self.models.insert(cli, next);
                cx.notify();
            }
            BridgeMsg::WorkspaceOpened { workspace, sessions } => {
                let wid = workspace.workspace_id.clone();
                let pedido = self.abertura.concluir();
                let abre_modal = {
                    let mut st = self.state.borrow_mut();
                    st.anexa_workspace(workspace, sessions);
                    st.active_workspace_id = Some(wid.clone());
                    st.deve_abrir_modal_nova_sessao(&wid, pedido)
                };
                self.resume_workspace_sessions(&wid);
                self.sync_right_workspace(cx);
                self.sync_list_len(true);
                if abre_modal {
                    self.open_new_session(cx);
                }
                cx.notify();
            }
            BridgeMsg::WorkspaceOpenFailed { error } => {
                self.abertura.falhou();
                self.state.borrow_mut().banner_error = Some(error);
                cx.notify();
            }
            BridgeMsg::WorkspaceClosed { workspace_id } => {
                self.state.borrow_mut().remove_workspace(&workspace_id);
                self.sync_list_len(false);
                cx.notify();
            }
            BridgeMsg::SessionCreated { session } => {
                self.creating_session = false;
                self.new_session_error = None;
                self.modal = Modal::None;
                let sid = session.session_id.clone();
                let wid = session.workspace_id.clone();
                {
                    let mut st = self.state.borrow_mut();
                    st.upsert_session(session);
                    if let Some(ws) = st.workspaces.iter_mut().find(|w| w.info.workspace_id == wid) {
                        ws.info.active_session_id = Some(sid.clone());
                    }
                    st.active_workspace_id = Some(wid.clone());
                    st.banner_error = None;
                }
                let _ = self.cmd.send(BridgeCmd::SelectSessionTab { workspace_id: wid, session_id: sid });
                self.sync_list_len(true);
                cx.notify();
            }
            BridgeMsg::CreateSessionFailed { error } => {
                self.creating_session = false;
                self.new_session_error = Some(error);
                cx.notify();
            }
            BridgeMsg::SessionResumedNative { session } => {
                let sid = session.session_id.clone();
                let is_selected = {
                    let mut st = self.state.borrow_mut();
                    let sel = st.selected_session_id() == Some(sid.as_str());
                    if let Some(sv) = st.sessions.get_mut(&sid) {
                        sv.info = session;
                        sv.resuming = false;
                        sv.resume_error = None;
                    } else {
                        st.upsert_session(session);
                    }
                    sel
                };
                if is_selected {
                    self.sync_list_len(true);
                }
                cx.notify();
            }
            BridgeMsg::SessionResumedPlanB { old_session_id, new_session } => {
                let new_sid = new_session.session_id.clone();
                let is_selected = {
                    let mut st = self.state.borrow_mut();
                    st.replace_with_plan_b(&old_session_id, new_session);
                    st.selected_session_id() == Some(new_sid.as_str())
                };
                // Sessão antiga deixou de existir: descarta o seletor dela e não grava o texto vivo nela.
                self.question_states.borrow_mut().esquece(&old_session_id);
                if self.question_input_sid.as_deref() == Some(old_session_id.as_str()) {
                    self.question_input_sid = None;
                }
                self.sync_question_input(cx);
                if is_selected {
                    self.sync_list_len(true);
                }
                cx.notify();
            }
            BridgeMsg::ResumeFailed { session_id, error } => {
                if let Some(sv) = self.state.borrow_mut().sessions.get_mut(&session_id) {
                    sv.resuming = false;
                    sv.info.state = SessionState::Inactive;
                    sv.resume_error = Some(error);
                }
                cx.notify();
            }
            BridgeMsg::DaemonEvent { session_id, seq, event } => {
                self.avisa_se_novo(&session_id, seq, &event);
                // Pergunta nova, resolvida ou fim do turno zera o seletor só dessa sessão.
                let zerou = self.question_states.borrow_mut().aplica_evento(&session_id, &event);
                if zerou && self.question_input_sid.as_deref() == Some(session_id.as_str()) {
                    self.question_other_input.update(cx, |t, cx| t.set_text("", cx));
                }
                let mut st = self.state.borrow_mut();
                let turn_done = matches!(event, luna_protocol::Event::TurnFinished { .. });
                let is_selected = st.selected_session_id() == Some(session_id.as_str());
                if let Some(s) = st.sessions.get_mut(&session_id) {
                    s.apply_event(seq, event);
                    if is_selected {
                        drop(st);
                        if turn_done {
                            self.sync_right_workspace(cx);
                            self.refresh_git(cx);
                            self.dispatch_next_queued(&session_id, cx);
                        }
                        self.sincroniza_itens();
                        cx.notify();
                        return;
                    }
                } else if let Some(owner_sid) = st.previous_owner.get(&session_id).cloned()
                    && let Some(owner) = st.sessions.get_mut(&owner_sid)
                {
                    owner.apply_previous_event(seq, event);
                    cx.notify();
                    return;
                }
                drop(st);
                if turn_done {
                    self.sync_right_workspace(cx);
                    self.refresh_git(cx);
                    self.dispatch_next_queued(&session_id, cx);
                }
                cx.notify();
            }
            BridgeMsg::SessionClosed { session_id } => {
                self.question_states.borrow_mut().esquece(&session_id);
                self.state.borrow_mut().remove_session(&session_id);
                self.sync_list_len(false);
                cx.notify();
            }
            BridgeMsg::SessionCleared { session_id, session_ref } => {
                self.question_states.borrow_mut().esquece(&session_id);
                self.state.borrow_mut().clear_session(&session_id, &session_ref);
                self.sync_list_len(false);
                cx.notify();
            }
            BridgeMsg::SessionTransferred { new_session } => {
                self.transfer_busy = false;
                self.popover = Popover::None;
                self.transfer_note_input.update(cx, |t, cx| t.set_text("", cx));
                let new_sid = new_session.session_id.clone();
                let wid = new_session.workspace_id.clone();
                {
                    let mut st = self.state.borrow_mut();
                    st.upsert_session(new_session);
                    if let Some(ws) = st.workspaces.iter_mut().find(|w| w.info.workspace_id == wid) {
                        ws.info.active_session_id = Some(new_sid.clone());
                    }
                    st.active_workspace_id = Some(wid);
                }
                self.sync_list_len(true);
                cx.notify();
            }
            BridgeMsg::TransferFailed { error } => {
                self.transfer_busy = false;
                self.state.borrow_mut().banner_error = Some(error);
                cx.notify();
            }
            BridgeMsg::EventsLagged => {}
            BridgeMsg::PluginsLoaded(list) => {
                self.plugins = list;
                cx.notify();
            }
            BridgeMsg::PluginInstalled(res) => {
                self.plugin_busy = false;
                match res {
                    Ok(info) => {
                        self.plugin_source_input.update(cx, |t, cx| t.set_text("", cx));
                        self.plugin_status = Some((
                            true,
                            format!(
                                "{} {} ({})",
                                self.tr("Plugin instalado:", "Plugin installed:"),
                                info.name,
                                info.version
                            ),
                        ));
                    }
                    Err(err) => {
                        self.plugin_status = Some((false, err));
                    }
                }
                cx.notify();
            }
            BridgeMsg::PluginRemoved { id, result } => {
                self.plugin_status = Some(match result {
                    Ok(()) => (true, format!("{} {id}", self.tr("Plugin removido:", "Plugin removed:"))),
                    Err(e) => (false, e),
                });
                cx.notify();
            }
            BridgeMsg::PluginActionFinished(res) => {
                match res {
                    Ok(r) => {
                        let msg = r
                            .output
                            .as_ref()
                            .and_then(|o| o.message.clone().or_else(|| o.log.clone()))
                            .unwrap_or_else(|| {
                                if r.success {
                                    format!("{} {}", r.plugin_id, r.action_id)
                                } else {
                                    r.stderr.trim().to_string()
                                }
                            });
                        self.plugin_status = Some((r.success, msg));
                    }
                    Err(e) => self.plugin_status = Some((false, e)),
                }
                cx.notify();
            }
            BridgeMsg::PluginPaneReady(res) => {
                match res {
                    Ok(launch) => {
                        self.open_plugin_in_terminal(
                            std::path::Path::new(&launch.cwd),
                            &launch.program,
                            &launch.args,
                            &launch.envs,
                            cx,
                        );
                    }
                    Err(e) => self.plugin_status = Some((false, e)),
                }
                cx.notify();
            }
            BridgeMsg::PluginLogsLoaded(logs) => {
                self.plugin_logs = logs;
                cx.notify();
            }
            BridgeMsg::PluginOutput(notif) => {
                self.handle_plugin_output(notif, cx);
            }
            BridgeMsg::ComputerControl { active } => {
                let rgb = self
                    .state
                    .borrow()
                    .selected()
                    .map(|s| match s.info.cli.as_str() {
                        "claude" => 0xD97757,
                        "codex" => 0x10A37F,
                        _ => 0xCBD5E1,
                    })
                    .unwrap_or(0x10A37F);
                self.computer_overlay.set_active(active, rgb);
            }
            BridgeMsg::QuestionRespondFailed { session_id, id, error } => {
                self.question_states.borrow_mut().destrava_envio(&session_id, &chave_da_pergunta(&id));
                self.state.borrow_mut().banner_error = Some(error);
                cx.notify();
            }
            BridgeMsg::PromptTurnBusy { session_id, text } => {
                {
                    let mut st = self.state.borrow_mut();
                    if let Some(s) = st.sessions.get_mut(&session_id) {
                        s.info.turn_active = true;
                        if matches!(s.info.status, None | Some(luna_protocol::State::Idle)) {
                            s.info.status = Some(luna_protocol::State::Working);
                        }
                        if s.items.last().is_some_and(|m| m.kind == ItemKind::User && m.text == text && m.id.starts_with("local-user-")) {
                            s.items.pop();
                        }
                        s.enqueue_prompt(text);
                    }
                }
                self.sync_list_len(false);
                cx.notify();
            }
            BridgeMsg::PromptFailed { session_id, error } => {
                {
                    let mut st = self.state.borrow_mut();
                    if let Some(s) = st.sessions.get_mut(&session_id) {
                        s.info.turn_active = false;
                        if s.info.status == Some(luna_protocol::State::Working) {
                            s.info.status = Some(luna_protocol::State::Idle);
                        }
                    }
                    st.banner_error = Some(error);
                }
                cx.notify();
            }
            BridgeMsg::Error(err) => {
                self.state.borrow_mut().banner_error = Some(err);
                cx.notify();
            }
        }
    }

    fn open_new_session(&mut self, cx: &mut Context<Self>) {
        if self.state.borrow().active_workspace().is_none() {
            return;
        }
        self.popover = Popover::None;
        self.new_session_error = None;
        self.creating_session = false;
        // Carrega sob demanda os modelos das CLIs ao abrir o modal '+'
        for cli in CLIS {
            self.ensure_models(cli);
        }
        // Seleciona a primeira CLI instalada caso a atual nao esteja instalada
        if self.models_state(self.new_cli).is_not_installed()
            && let Some(first_ok) = CLIS.iter().copied().find(|c| !self.models_state(c).is_not_installed())
        {
            self.new_cli = first_ok;
        }
        self.modal = Modal::NewSession;
        cx.notify();
    }

    fn start_new_session(&mut self, cli: &'static str, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        let Some((wid, cwd)) = self
            .state
            .borrow()
            .active_workspace()
            .map(|w| (w.info.workspace_id.clone(), w.info.path.clone()))
        else {
            return;
        };
        self.new_cli = cli;
        self.creating_session = true;
        self.new_session_error = None;
        let _ = self.cmd.send(BridgeCmd::CreateSession {
            cli: cli.to_string(),
            cwd,
            workspace_id: Some(wid),
        });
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
        self.search_cache.get_mut().invalida();
        let handle = self.search_input.read(cx).focus_handle(cx);
        window.focus(&handle);
        cx.notify();
    }

    fn close_overlays(&mut self, _: &CloseModal, window: &mut Window, cx: &mut Context<Self>) {
        // Esc cancela o modal de descarte do Git (G2.25) sem mexer no resto.
        if self.git_state.confirmacao.alvo().is_some() {
            self.git_state.confirmacao.cancela();
            cx.notify();
            return;
        }
        // Esc fecha primeiro o menu «/» (P9), sem mexer no resto.
        if self.fecha_menu_slash(cx) {
            cx.notify();
            return;
        }
        let menu_commit = self.fecha_menu_commit();
        let menu_branch = std::mem::take(&mut self.git_ui.menu_branch);
        if self.modal != Modal::None || self.popover != Popover::None || menu_commit || menu_branch {
            self.modal = Modal::None;
            self.popover = Popover::None;
            cx.notify();
        } else if is_narrow(largura_janela(window)) && self.right_tab.is_some() {
            // Janela estreita: Esc fecha o painel sobreposto.
            self.fecha_painel_direito();
            cx.notify();
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.sidebar_rail = !self.prefs.sidebar_rail;
        self.prefs.save();
        cx.notify();
    }

    fn on_save_file(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        if self.file_editor.is_open() {
            self.save_open_file(cx);
        }
    }
}

impl Focusable for LunaApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn summarize_tool_detail(detail: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(detail)
        && let Some(obj) = v.as_object()
    {
        for key in ["command", "cmd", "path", "file_path", "pattern", "query", "cwd"] {
            if let Some(val) = obj.get(key).and_then(|x| x.as_str()) {
                return val.to_string();
            }
        }
    }
    detail.to_string()
}

fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        let m = n as f64 / 1_000_000.0;
        if (m - m.round()).abs() < 0.05 {
            format!("{}M", m.round() as u64)
        } else {
            format!("{m:.1}M")
        }
    } else if n >= 1_000 {
        format!("{}k", (n as f64 / 1_000.0).round() as u64)
    } else {
        n.to_string()
    }
}

fn render_context_ring(used: u64, limit: u64, p: Palette) -> gpui::Div {
    let ratio = if limit > 0 { (used as f32 / limit as f32).clamp(0.0, 1.0) } else { 0.0 };
    let pct = (ratio * 100.0).round() as u64;
    let ring_col: gpui::Rgba = if ratio >= 0.9 {
        p.status_error.into()
    } else if ratio >= 0.75 {
        p.status_permission.into()
    } else {
        p.text_bold_accent.into()
    };
    let track_col: gpui::Rgba = p.border_hover.into();

    let ring = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let cx = f32::from(bounds.origin.x) + w * 0.5;
            let cy = f32::from(bounds.origin.y) + h * 0.5;
            let r = (w.min(h) * 0.5 - 1.5).max(2.0);
            let steps = 28usize;

            let mut track = gpui::PathBuilder::stroke(px(1.8));
            for i in 0..=steps {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                let pt = gpui::Point::new(px(cx + r * a.cos()), px(cy + r * a.sin()));
                if i == 0 {
                    track.move_to(pt);
                } else {
                    track.line_to(pt);
                }
            }
            if let Ok(path) = track.build() {
                window.paint_path(path, track_col);
            }

            if ratio > 0.01 {
                let arc_steps = ((steps as f32 * ratio).ceil() as usize).max(2);
                let mut prog = gpui::PathBuilder::stroke(px(1.8));
                for i in 0..=arc_steps {
                    let frac = (i as f32 / arc_steps as f32) * ratio;
                    let a = frac * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let pt = gpui::Point::new(px(cx + r * a.cos()), px(cy + r * a.sin()));
                    if i == 0 {
                        prog.move_to(pt);
                    } else {
                        prog.line_to(pt);
                    }
                }
                if let Ok(path) = prog.build() {
                    window.paint_path(path, ring_col);
                }
            }
        },
    )
    .size(px(14.));

    div()
        .flex()
        .items_center()
        .gap_1()
        .px_1p5()
        .py_0p5()
        .text_xs()
        .text_color(if used > 0 { p.text_muted } else { p.text_subtle })
        .child(ring)
        .child(format!("{pct}%"))
}

/// Uma barra de janela (5 h ou semanal). Sem dado (`None`) mostra `—` em `text-subtle`.
fn render_quota_bar(label: &str, janela: Option<&quotas::QuotaWindow>, p: Palette) -> gpui::Div {
    let pct_txt = janela.map_or_else(|| "—".to_string(), |w| format!("{}%", w.pct.round() as u64));
    let frac = janela.map_or(0.0, |w| (w.pct / 100.0).clamp(0.0, 1.0));
    let reseta = janela.map_or_else(|| "Reseta em —".to_string(), |w| format!("Reseta em {}", w.resets_in));
    let pct_cor = if janela.is_some() { p.text_muted } else { p.text_subtle };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(11.)).text_color(p.text_muted).child(label.to_string()))
                .child(div().text_size(px(11.5)).text_color(pct_cor).child(pct_txt)),
        )
        .child(
            div()
                .w_full()
                .h(px(6.))
                .rounded(px(3.))
                .bg(p.bg_base)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_hidden()
                .child(div().h_full().w(gpui::relative(frac)).bg(p.text_primary)),
        )
        .child(div().text_size(px(11.)).text_color(p.text_subtle).child(reseta))
}

/// Bloco de uma CLI no balão: nome e nota de indisponibilidade, ou as duas barras.
fn render_quota_cli(q: &CliQuota, p: Palette) -> gpui::Div {
    let brand = cli_brand_color(q.cli, p.text_primary);
    let cabeca = div()
        .flex()
        .items_center()
        .gap_1p5()
        .child(cli_badge(q.cli, px(12.), brand, p))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(cli_display_name(q.cli)),
        );
    let bloco = div()
        .pt_2()
        .border_t_1()
        .border_color(p.border_subtle)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(cabeca);
    match &q.note {
        Some(nota) => bloco.child(div().text_size(px(10.5)).text_color(p.text_subtle).child(nota.clone())),
        None => bloco
            .child(render_quota_bar("Janela de 5 h", q.five_hour.as_ref(), p))
            .child(render_quota_bar("Semanal", q.weekly.as_ref(), p)),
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

#[allow(clippy::too_many_arguments)]
fn wrap_copyable_message(
    idx: usize,
    item: &ChatItem,
    align_right: bool,
    _lang: Lang,
    copied_msg: Rc<RefCell<Option<(String, Instant)>>>,
    body: gpui::Div,
    p: Palette,
    cx: &mut Context<LunaApp>,
) -> gpui::AnyElement {
    let is_copied = copied_msg
        .borrow()
        .as_ref()
        .is_some_and(|(id, ts)| id == &item.id && ts.elapsed() < Duration::from_secs(2));
    let text_to_copy = item.text.clone();
    let item_id = item.id.clone();
    let copy_icon = if is_copied { "icons/check.svg" } else { "icons/copy.svg" };
    let copy_color = if is_copied { p.status_idle } else { p.text_muted };
    let copy_btn = div()
        .id(("copy-msg", idx))
        .size(px(24.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(!is_copied, |d| d.opacity(0.).group_hover("msg_hover", |s| s.opacity(1.)))
        .hover(move |s| s.bg(p.bg_surface))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text_to_copy.clone()));
            *copied_msg.borrow_mut() = Some((item_id.clone(), Instant::now()));
            cx.notify();
        }))
        .child(icon(copy_icon, px(13.), copy_color));

    div()
        .id(("msg-wrap", idx))
        .group("msg_hover")
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .when(align_right, |d| d.items_end())
        .when(!align_right, |d| d.items_start())
        .child(body)
        .when(!item.text.trim().is_empty(), |d| d.child(copy_btn))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_chat_item(
    idx: usize,
    item: &ChatItem,
    streaming: bool,
    lang: Lang,
    state: Rc<RefCell<AppState>>,
    copied_msg: Rc<RefCell<Option<(String, Instant)>>>,
    text_sel: Rc<RefCell<selectable_text::TextSelection>>,
    visual_cache: Rc<RefCell<visuals::VisualPreviewCache>>,
    (p, chat_max_w): (Palette, f32),
    cx: &mut Context<LunaApp>,
) -> gpui::AnyElement {
    let row = match &item.kind {
        ItemKind::User => wrap_copyable_message(
            idx,
            item,
            true,
            lang,
            copied_msg,
            div()
                .max_w(px(560.))
                .px_3()
                .py_2()
                .rounded(px(10.))
                .bg(p.bg_surface_elevated)
                .text_color(p.text_primary)
                .text_sm()
                .child(selectable_text::SelectableText::new(
                    format!("msg-user-{}-{}", idx, item.id),
                    item.text.clone(),
                    vec![],
                    text_sel,
                    p.bg_selection,
                )),
            p,
            cx,
        ),
        ItemKind::Assistant => {
            let (sid_opt, cwd_opt) = {
                let st = state.borrow();
                let sid = st.selected_session_id().map(str::to_string);
                let cwd = st.active_workspace().map(|w| w.info.path.clone());
                (sid, cwd)
            };
            let clean_md = visuals::strip_visual_directives(&item.text);
            let mut body = markdown::render_markdown_selectable(
                &format!("msg-asst-{}-{}", idx, item.id),
                &clean_md,
                p,
                chat_max_w,
                text_sel,
            );
            if let Some(vis_block) = visuals::render_visuals_block(
                idx,
                &item.text,
                sid_opt.as_deref(),
                cwd_opt.as_deref(),
                &mut visual_cache.borrow_mut(),
                p,
                cx,
            ) {
                body = div().w_full().flex().flex_col().gap_2().child(body).child(vis_block);
            }
            wrap_copyable_message(idx, item, false, lang, copied_msg, body, p, cx)
        }
        ItemKind::System => wrap_copyable_message(
            idx,
            item,
            false,
            lang,
            copied_msg,
            div()
                .px_3()
                .py_2()
                .rounded(px(7.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.perm_border)
                .text_color(p.allow_all_text)
                .text_xs()
                .child(selectable_text::SelectableText::new(
                    format!("msg-sys-{}-{}", idx, item.id),
                    item.text.clone(),
                    vec![],
                    text_sel,
                    p.bg_selection,
                )),
            p,
            cx,
        ),
        ItemKind::Reasoning => {
            if item.text.trim().is_empty() && !streaming {
                return div().into_any_element();
            }
            render_reasoning_row(idx, item, streaming, lang, state, p, cx).into_any_element()
        }
        ItemKind::Tool { name, status } => {
            let body = if item.text.is_empty() { item.detail.clone() } else { item.text.clone() };
            render_compact_row(idx, name, &item.detail, status, status == "completed", item.expanded, &body, state, p, cx).into_any_element()
        }
    };

    div().w_full().py_1p5().child(row).into_any_element()
}

fn render_reasoning_row(
    idx: usize,
    item: &ChatItem,
    streaming: bool,
    lang: Lang,
    state: Rc<RefCell<AppState>>,
    p: Palette,
    cx: &mut Context<LunaApp>,
) -> gpui::Div {
    let label = match (streaming, lang) {
        (true, Lang::PtBr) => "Pensando...",
        (true, Lang::En) => "Thinking...",
        (false, Lang::PtBr) => "Raciocínio",
        (false, Lang::En) => "Reasoning",
    };
    let chevron = if item.expanded { "▾" } else { "▸" };
    let trigger = div()
        .id(("reasoning-head", idx))
        .flex()
        .items_center()
        .gap_1p5()
        .px_1p5()
        .py_0p5()
        .rounded(px(6.))
        .cursor_pointer()
        .text_xs()
        .text_color(p.text_muted)
        .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
        .on_click(cx.listener(move |_, _: &gpui::ClickEvent, _, cx| {
            if let Some(s) = state.borrow_mut().selected_mut()
                && let Some(it) = s.items.get_mut(idx)
            {
                it.expanded = !it.expanded;
            }
            cx.notify();
        }))
        .child(div().text_color(p.text_subtle).child(chevron))
        .when(streaming, |d| d.child(div().w(px(6.)).h(px(6.)).rounded_full().bg(p.status_working)))
        .child(label);

    let mut wrap = div().flex().flex_col().items_start().child(trigger);
    if item.expanded && !item.text.trim().is_empty() {
        wrap = wrap.child(
            div()
                .w_full()
                .mt_1p5()
                .ml(px(5.))
                .pl_3()
                .py_0p5()
                .border_l_2()
                .border_color(p.border_hover)
                .text_xs()
                .text_color(p.text_muted)
                .child(item.text.clone()),
        );
    }
    wrap
}

fn render_readonly_item(item: &ChatItem, known: &[CommandInfo], p: Palette) -> gpui::Div {
    let row = match &item.kind {
        ItemKind::User => match command_card_view::card_do_historico(item, known) {
            // Histórico: card estático, sem feixe (P10, PR 12).
            Some(card) => command_card_view::render_bolha_comando(&card, p),
            None => div().flex().justify_end().child(
                div()
                    .max_w(px(560.))
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .bg(p.bg_surface_elevated)
                    .text_color(p.text_muted)
                    .text_xs()
                    .child(item.text.clone()),
            ),
        },
        ItemKind::Assistant => div().text_color(p.text_muted).text_xs().child(item.text.clone()),
        ItemKind::System => div()
            .px_2p5()
            .py_1p5()
            .rounded(px(6.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .text_color(p.text_subtle)
            .text_xs()
            .child(item.text.clone()),
        ItemKind::Reasoning => {
            if item.text.trim().is_empty() {
                div()
            } else {
                div()
                    .px_1p5()
                    .py_0p5()
                    .text_xs()
                    .text_color(p.text_subtle)
                    .child("▸ Raciocínio")
            }
        }
        ItemKind::Tool { name, status } => div()
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .bg(p.bg_surface)
            .text_xs()
            .text_color(p.text_subtle)
            .child(format!("{name} · {status}")),
    };
    div().w_full().py_1().child(row)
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
                .child(
                    uma_linha(div().flex_1().min_w_0().text_xs().text_color(p.text_subtle))
                        .child(preview.to_string()),
                ),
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let window_w = largura_janela(window);
        let narrow = is_narrow(window_w);
        // Janela estreita força o rail à esquerda, sem alterar `prefs.sidebar_rail` (vale de novo ao alargar).
        let rail = self.prefs.sidebar_rail || narrow;
        let left_target = if rail { 44.0 } else { 204.0 };
        self.left_anim.set_target(left_target);
        // O alvo da animação é a preferência; o teto da janela limita só o que é exibido (sem mudar a preferência).
        let right_target = if self.right_tab.is_some() { self.prefs.right_width } else { 0.0 };
        self.right_anim.set_target(right_target);

        let (left_w, left_busy) = self.left_anim.step();
        let (right_anim_w, right_busy) = self.right_anim.step();
        let right_w = right_anim_w.min(right_panel_max(window_w, narrow));
        if left_busy || right_busy {
            window.request_animation_frame();
        }

        let sidebar = div()
            .flex_none()
            .w(px(left_w))
            .h_full()
            .overflow_hidden()
            .child(self.render_sidebar(p, rail, cx));
        let main = self.render_main(p, window, cx);
        let split_editor = self.render_split_editor(p, cx);
        let right_panel = self.render_right_panel(right_w, narrow, p, cx);
        let right_rail = self.render_right_rail(p, cx);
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
            .on_action(cx.listener(Self::on_save_file))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| {
                let txt = this.text_selection.borrow().selected_text.clone();
                if !txt.is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(txt));
                }
            }))
            // Enter confirma o modal de descarte do Git (G2.25); o foco fica no root ao armar.
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "enter" && this.git_state.confirmacao.alvo().is_some() {
                    this.confirma_descarte_git(cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                if let Some((start_x, start_w)) = this.right_drag {
                    let cur_x: f32 = ev.position.x.into();
                    let next_w = clamp_right_width(start_w + (start_x - cur_x), largura_janela(window));
                    this.prefs.right_width = next_w;
                    this.right_anim.snap_to(next_w);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if this.right_drag.take().is_some() {
                        this.prefs.save();
                    }
                }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.popover != Popover::None {
                    this.popover = Popover::None;
                    cx.notify();
                }
                // Clique fora fecha o menu do commit (P11, mesmo padrão do balão de cotas).
                if this.fecha_menu_commit() {
                    cx.notify();
                }
            }))
            .child(sidebar);

        if let Some(ed) = split_editor {
            root = root.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .child(div().w(gpui::relative(0.38)).min_w(px(260.)).h_full().flex().child(main))
                    .child(ed),
            );
        } else {
            root = root.child(main);
        }

        if let Some(rp) = right_panel {
            if narrow {
                // Janela estreita: fundo escurecido e painel por cima do chat, à esquerda do rail direito.
                root = root.child(self.render_painel_backdrop(p, cx)).child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(tokens::SIDEBAR_RAIL_WIDTH)
                        .w(px(right_w))
                        .child(rp),
                );
            } else {
                root = root.child(rp);
            }
        }
        root = root.child(right_rail);

        if self.popover == Popover::Quotas {
            root = root.child(self.render_quotas_popover(p, cx));
        }

        if let Some(m) = modal {
            root = root.child(m);
        } else if let Some(m) = self.render_modal_descarte_git(p, cx) {
            root = root.child(m);
        }
        root
    }
}

impl LunaApp {
    fn render_quotas_popover(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut pop = div()
            .id("pop-quotas")
            .absolute()
            .bottom(px(52.))
            .left(px(8.))
            .w(px(260.))
            .p_3()
            .rounded(px(10.))
            .bg(p.bg_surface_elevated)
            .border_1()
            .border_color(p.border_hover)
            .shadow(vec![sombra_card()])
            .flex()
            .flex_col()
            .gap_2()
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child("Cotas"),
            );
        for q in self.quotas_exibidas() {
            pop = pop.child(render_quota_cli(&q, p));
        }
        pop.child(self.render_quotas_rodape(p, cx))
    }

    /// Sem dado ainda, mostra as quatro CLIs sem valores (`—`).
    fn quotas_exibidas(&self) -> Vec<CliQuota> {
        if !self.quotas.is_empty() {
            return self.quotas.clone();
        }
        CLIS.iter()
            .map(|&cli| CliQuota {
                cli,
                five_hour: None,
                weekly: None,
                note: None,
            })
            .collect()
    }

    /// Rodapé: idade do dado, `falha ao atualizar` (discreto) e o botão Atualizar.
    fn render_quotas_rodape(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut info = div().flex().items_center().gap_1p5().min_w_0();
        if self.quotas_loading {
            // Ponto fixo: o código ainda não tem animação de pulso.
            info = info.child(div().size(px(6.)).rounded_full().bg(p.status_idle));
        }
        if let Some(t) = self.quotas_updated_at {
            info = info.child(
                div()
                    .text_size(px(11.))
                    .text_color(p.text_muted)
                    .child(age_label(t.elapsed().as_secs())),
            );
        }
        if self.quotas_failed {
            info = info.child(div().text_size(px(11.)).text_color(p.text_subtle).child("falha ao atualizar"));
        }
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(info)
            .child(
                div()
                    .id("quotas-refresh")
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded(px(6.))
                    .text_size(px(11.5))
                    .text_color(p.text_primary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_quotas(cx)))
                    .child("Atualizar"),
            )
    }

    /// `rail`: sidebar em modo rail (preferência do usuário ou janela estreita).
    fn render_sidebar(&self, p: Palette, rail: bool, cx: &mut Context<Self>) -> gpui::Div {
        let st = self.state.borrow();
        let active_wid = st.active_workspace_id.clone();
        let active_cwd = st.active_workspace().map(|w| w.info.path.clone()).unwrap_or_default();
        let daemon_text = match &st.daemon_version {
            Some(v) => format!("daemon · v{v}"),
            None => self.tr("conectando...", "connecting...").into(),
        };
        let daemon_dot = if st.daemon_version.is_some() { p.status_idle } else { p.status_working };

        if rail {
            let mut rail_spaces = div().flex().flex_col().items_center().gap_1p5().mt_2();
            for (wi, ws) in st.workspaces.iter().enumerate() {
                let wid = ws.info.workspace_id.clone();
                let is_active = active_wid.as_deref() == Some(wid.as_str());
                let initial = rail_initials(&ws.info.name);
                let urgent = st.workspace_urgent_state(&wid);
                rail_spaces = rail_spaces.child(
                    div()
                        .id(("rail-space", wi))
                        .relative()
                        .size(px(30.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .border_1()
                        .when(is_active, |d| d.bg(p.bg_surface_elevated).border_color(p.border_hover).text_color(p.text_primary))
                        .when(!is_active, |d| {
                            d.border_color(p.border_subtle)
                                .text_color(p.text_muted)
                                .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_workspace_pelo_usuario(wid.clone(), cx);
                        }))
                        .text_xs()
                        .child(initial)
                        .when_some(urgent, |d, u| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom(px(2.))
                                    .right(px(2.))
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(p.status_color(u)),
                            )
                        }),
                );
            }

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
                                .id("rail-luna")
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
                                .child(icon("icons/luna.svg", px(17.), p.text_primary)),
                        )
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
                                .id("rail-open-folder")
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.bg_surface))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_folder_picker(cx);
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
                        .child(rail_spaces),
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
                                .id("rail-quotas")
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .when(self.popover == Popover::Quotas, |d| d.bg(p.bg_surface_elevated))
                                .hover(move |s| s.bg(p.bg_surface))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_quotas_popover(cx);
                                }))
                                .child(icon(
                                    "icons/gauge.svg",
                                    px(15.),
                                    if self.popover == Popover::Quotas { p.text_bold_accent } else { p.text_muted },
                                )),
                        )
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

        // Spaces (P1: somente workspaces abertos, com ponto de estado urgente e Fechar no hover)
        let mut spaces_box = div().flex().flex_col().gap_0p5().flex_1().overflow_y_hidden().px_2().pb_2();
        for (wi, ws) in st.workspaces.iter().enumerate() {
            let wid = ws.info.workspace_id.clone();
            let wid_close = wid.clone();
            let is_active = active_wid.as_deref() == Some(wid.as_str());
            let initial: String = ws.info.name.chars().take(1).collect::<String>().to_uppercase();
            let urgent = st.workspace_urgent_state(&wid);

            spaces_box = spaces_box.child(
                div()
                    .id(("space-row", wi))
                    .group("space_row")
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
                        this.select_workspace_pelo_usuario(wid.clone(), cx);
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
                    .child(uma_linha(div().flex_1().min_w_0().text_xs()).child(ws.info.name.clone()))
                    .child(
                        div()
                            .id(("space-close", wi))
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .text_size(px(10.))
                            .text_color(p.text_subtle)
                            .opacity(0.)
                            .group_hover("space_row", |s| s.opacity(1.))
                            .hover(move |s| s.bg(p.bg_base).text_color(p.status_error))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.request_close_workspace(wid_close.clone(), cx);
                            }))
                            .child(self.tr("Fechar", "Close")),
                    )
                    .when_some(urgent, |d, u| {
                        d.child(div().flex_none().size(px(7.)).rounded_full().bg(p.status_color(u)))
                    }),
            );
        }

        if st.workspaces.is_empty() {
            spaces_box = spaces_box.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(p.text_subtle)
                    .child(self.tr("Clique + para abrir uma pasta", "Click + to open a folder")),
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
                            .child(icon("icons/luna.svg", px(16.), p.text_primary))
                            .child(div().text_sm().text_color(p.text_primary).child("Luna Code"))
                            .when(is_dev_mode(), |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(p.allow_all_bg)
                                        .border_1()
                                        .border_color(p.perm_border)
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.allow_all_text)
                                        .child("DEV"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-search")
                                    .size(px(24.))
                                    .rounded(px(5.))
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
                                    .id("btn-collapse")
                                    .size(px(24.))
                                    .rounded(px(5.))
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
                    .child(div().text_xs().text_color(p.text_subtle).child("Spaces"))
                    .child(
                        div()
                            .id("btn-open-folder")
                            .size(px(22.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.bg_surface))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_folder_picker(cx);
                            }))
                            .child(icon("icons/plus.svg", px(13.), p.text_muted)),
                    ),
            )
            .child(spaces_box)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_2p5()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-settings")
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1p5()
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
                                    .child(self.tr("Configurações", "Settings"))
                                    .when(
                                        matches!(self.update_status, UpdateStatus::Available(_))
                                            || self.cli_updates.iter().any(|c| c.update_available),
                                        |d| {
                                            d.child(
                                                div()
                                                    .ml_auto()
                                                    .size(px(7.))
                                                    .rounded_full()
                                                    .bg(p.status_idle),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-quotas")
                                    .flex_none()
                                    .size(px(28.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(self.popover == Popover::Quotas, |d| d.bg(p.bg_surface_elevated))
                                    .hover(move |s| s.bg(p.bg_surface))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_quotas_popover(cx);
                                    }))
                                    .child(icon(
                                        "icons/gauge.svg",
                                        px(14.),
                                        if self.popover == Popover::Quotas { p.text_bold_accent } else { p.text_muted },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .text_xs()
                            .text_color(p.text_subtle)
                            .child(div().flex_none().size(px(6.)).rounded_full().bg(daemon_dot))
                            .child(div().flex_none().child(daemon_text))
                            .when(!active_cwd.is_empty(), |d| {
                                d.child(uma_linha(div().flex_1().min_w_0()).child(active_cwd))
                            }),
                    ),
            )
    }

    fn render_main(&self, p: Palette, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::Div {
        let st = self.state.borrow();
        let banner_error = st.banner_error.clone();
        let active_ws = st.active_workspace();
        let active_wid = active_ws.map(|w| w.info.workspace_id.clone());
        let selected = st.selected();

        // P2: Cabecalho com uma aba por sessao do workspace ativo + '+' fixo a direita
        let space_sessions = st.sessions_in_active_workspace();
        let mut tabs_left = div()
            .id("tabs-strip")
            .flex()
            .items_center()
            .gap_1()
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .scrollbar_width(px(4.));
        for s in space_sessions {
            let is_act = selected.is_some_and(|cur| cur.info.session_id == s.info.session_id);
            let is_inactive = s.is_inactive();
            let sid_tab = s.info.session_id.clone();
            let sid_ren = s.info.session_id.clone();
            let sid_close = s.info.session_id.clone();
            let wid_tab = active_wid.clone().unwrap_or_default();
            let title = s.title_or_default(self.prefs.lang);
            let title_ren = title.clone();

            let cli_col = if is_inactive {
                p.text_muted
            } else {
                cli_brand_color(&s.info.cli, p.text_primary)
            };
            let title_col = if is_inactive {
                p.text_muted
            } else if is_act {
                p.text_primary
            } else {
                p.text_muted
            };
            let dot_col = if is_inactive {
                p.text_subtle
            } else {
                s.info.status.map(|st| p.status_color(st)).unwrap_or(p.text_subtle)
            };

            tabs_left = tabs_left.child(
                div()
                    .id(SharedString::from(format!("tab-{}", s.info.session_id)))
                    .group("tab_row")
                    .relative()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .max_w(px(210.))
                    .px_2p5()
                    .py_1()
                    .rounded(px(7.))
                    .border_1()
                    .cursor_pointer()
                    .when(is_act, |d| d.bg(p.bg_surface_elevated).border_color(p.border_subtle).text_color(p.text_primary))
                    .when(is_act, |d| {
                        d.child(tab_beam::render_tab_beam(
                            self.beam_epoch,
                            &s.info.cli,
                            s.info.turn_active,
                            px(7.),
                        ))
                    })
                    .when(!is_act, |d| {
                        d.border_color(rgba(0x00000000))
                            .text_color(p.text_muted)
                            .hover(move |st| st.bg(p.bg_surface).text_color(p.text_primary))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        {
                            let mut st = this.state.borrow_mut();
                            if let Some(ws) = st.workspaces.iter_mut().find(|w| w.info.workspace_id == wid_tab) {
                                ws.info.active_session_id = Some(sid_tab.clone());
                            }
                        }
                        let _ = this.cmd.send(BridgeCmd::SelectSessionTab {
                            workspace_id: wid_tab.clone(),
                            session_id: sid_tab.clone(),
                        });
                        this.sync_list_len(true);
                        this.sync_question_input(cx);
                        cx.notify();
                    }))
                    .child(cli_badge(&s.info.cli, px(13.), cli_col, p))
                    .child(uma_linha(div().flex_1().min_w_0().text_xs().text_color(title_col)).child(title))
                    .child(div().flex_none().size(px(6.)).rounded_full().bg(dot_col))
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-ren-{}", s.info.session_id)))
                            .flex_none()
                            .size(px(14.))
                            .rounded(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover("tab_row", |st| st.opacity(1.))
                            .hover(move |st| st.bg(p.bg_base))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_rename(sid_ren.clone(), title_ren.clone(), window, cx);
                            }))
                            .child(icon("icons/edit.svg", px(10.), p.text_subtle)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{}", s.info.session_id)))
                            .flex_none()
                            .size(px(14.))
                            .rounded(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover("tab_row", |st| st.opacity(1.))
                            .hover(move |st| st.bg(p.bg_base))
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

        let has_ws = active_ws.is_some();
        let allow_all = selected.is_some_and(|s| s.is_allow_all());

        let add_btn = div()
            .id("hdr-add-session")
            .flex_none()
            .size(px(28.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .when(has_ws, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_new_session(cx);
                    }))
            })
            .when(!has_ws, |d| d.opacity(0.35))
            .child(icon("icons/plus.svg", px(14.), p.text_muted));

        let can_transfer = selected.is_some_and(|s| !s.info.turn_active) && !self.transfer_busy;
        let current_cli = selected.map(|s| s.info.cli.clone());
        let transfer_btn = div()
            .id("hdr-transfer-session")
            .flex_none()
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(if self.popover == Popover::Transfer { p.border_hover } else { p.border_subtle })
            .bg(if self.popover == Popover::Transfer { p.bg_surface_elevated } else { p.bg_surface })
            .text_xs()
            .text_color(if can_transfer { p.text_primary } else { p.text_subtle })
            .when(can_transfer, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface_elevated).border_color(p.border_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.popover == Popover::Transfer {
                            this.popover = Popover::None;
                        } else {
                            let next_cli = match current_cli.as_deref() {
                                Some("claude") => "codex",
                                _ => "claude",
                            };
                            this.transfer_cli = next_cli;
                            this.transfer_model = None;
                            this.transfer_effort = None;
                            for c in ["claude", "codex", "opencode", "antigravity"] {
                                this.ensure_models(c);
                            }
                            this.popover = Popover::Transfer;
                            let h = this.transfer_note_input.read(cx).focus_handle(cx);
                            window.focus(&h);
                        }
                        cx.notify();
                    }))
            })
            .when(!can_transfer, |d| d.opacity(0.45))
            .child(self.tr("Transferir", "Transfer"));

        let plugins_btn = div()
            .id("btn-plugins-menu")
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(if self.popover == Popover::Plugins { p.border_hover } else { p.border_subtle })
            .bg(if self.popover == Popover::Plugins { p.bg_surface_elevated } else { p.bg_surface })
            .text_xs()
            .text_color(if self.popover == Popover::Plugins { p.text_primary } else { p.text_muted })
            .cursor_pointer()
            .hover(move |s| s.bg(p.bg_surface_elevated).text_color(p.text_primary))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.popover = if this.popover == Popover::Plugins { Popover::None } else { Popover::Plugins };
                if this.popover == Popover::Plugins {
                    let _ = this.cmd.send(BridgeCmd::ListPlugins);
                }
                cx.notify();
            }))
            .child("Plugins");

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
                    .child(plugins_btn)
                    .child(transfer_btn)
                    .child(add_btn),
            );

        // Conteudo principal (empty state, stream, plano B, inativa, CLI ausente/sem login)
        let stream = self.render_stream(&st, active_ws, selected, p, cx);

        // Dock inferior (permissao + composer)
        let dock = self.render_dock(selected, p, window, cx);

        let mut main = div().relative().flex().flex_col().flex_1().min_w_0().h_full().child(header);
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
        if let Some((title, body, level, at)) = self.plugin_toast.clone()
            && at.elapsed() < std::time::Duration::from_secs(6)
        {
            let border = if level == "error" {
                p.status_error
            } else if level == "warning" {
                p.perm_border
            } else {
                p.border_hover
            };
            main = main.child(
                div()
                    .id("plugin-toast-banner")
                    .px_4()
                    .py_1p5()
                    .bg(p.bg_surface_elevated)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.plugin_toast = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(if body.is_empty() { title } else { format!("{title} — {body}") }),
                    )
                    .child(div().text_xs().text_color(p.text_muted).child("✕")),
            );
        }
        main = main.child(stream).child(dock);
        if self.popover == Popover::Transfer {
            main = main.child(self.render_transfer_popover(p, cx));
        } else if self.popover == Popover::Plugins {
            main = main.child(self.render_plugins_popover(p, cx));
        }
        main
    }

    fn match_plugin_slash_command(&self, texto: &str) -> Option<(String, String, Option<String>)> {
        let trimmed = texto.trim();
        let after_slash = trimmed.strip_prefix('/')?;
        let mut parts = after_slash.splitn(2, char::is_whitespace);
        let cmd_name = parts.next()?.trim();
        if cmd_name.is_empty() {
            return None;
        }
        let rest = parts.next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        for plugin in &self.plugins {
            if !plugin.enabled || !plugin.compatible {
                continue;
            }
            for cmd in &plugin.commands {
                if cmd.name.trim_start_matches('/').eq_ignore_ascii_case(cmd_name) {
                    return Some((plugin.id.clone(), cmd_name.to_string(), rest));
                }
            }
        }
        None
    }

    fn render_plugins_popover(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let ws_path = self.active_workspace_path();
        let mut pop = div()
            .id("pop-plugins")
            .absolute()
            .top(px(48.))
            .right(px(12.))
            .w(px(300.))
            .max_h(px(380.))
            .overflow_y_scroll()
            .p_3()
            .rounded(px(10.))
            .bg(p.bg_surface_elevated)
            .border_1()
            .border_color(p.border_hover)
            .shadow(vec![sombra_card()])
            .flex()
            .flex_col()
            .gap_2()
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(p.text_primary).child("Plugins"))
                    .child(
                        div()
                            .id("pop-plugins-manage")
                            .text_xs()
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(p.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.popover = Popover::None;
                                this.settings_section = SettingsSection::Plugins;
                                this.modal = Modal::Settings;
                                let _ = this.cmd.send(BridgeCmd::ListPlugins);
                                cx.notify();
                            }))
                            .child(self.tr("Gerenciar...", "Manage...")),
                    ),
            );

        let active_plugins: Vec<_> = self
            .plugins
            .iter()
            .filter(|pl| pl.enabled && pl.compatible && (!pl.panes.is_empty() || !pl.actions.is_empty()))
            .collect();

        if active_plugins.is_empty() {
            pop = pop.child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(self.tr(
                        "Nenhum plugin ativo com ações ou painéis.",
                        "No active plugins with actions or panes.",
                    )),
            );
        } else {
            for (p_idx, plugin) in active_plugins.into_iter().enumerate() {
                pop = pop.child(
                    div()
                        .pt_1()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child(plugin.name.clone()),
                );
                for (pn_idx, pane) in plugin.panes.iter().enumerate() {
                    let pid = plugin.id.clone();
                    let pane_id = pane.id.clone();
                    let ws = ws_path.clone();
                    pop = pop.child(
                        div()
                            .id(("pop-pane", p_idx * 100 + pn_idx))
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(p.bg_base)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(move |s| s.border_color(p.border_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.popover = Popover::None;
                                let _ = this.cmd.send(BridgeCmd::OpenPluginPane {
                                    id: pid.clone(),
                                    pane_id: pane_id.clone(),
                                    workspace_path: ws.clone(),
                                    args: None,
                                });
                                cx.notify();
                            }))
                            .child(div().text_xs().text_color(p.text_primary).child(pane.title.clone()))
                            .child(div().text_xs().text_color(p.text_muted).child("Terminal")),
                    );
                }
                for (a_idx, action) in plugin.actions.iter().enumerate() {
                    let pid = plugin.id.clone();
                    let aid = action.id.clone();
                    let ws = ws_path.clone();
                    pop = pop.child(
                        div()
                            .id(("pop-act", p_idx * 100 + a_idx))
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(p.bg_base)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(move |s| s.border_color(p.border_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.popover = Popover::None;
                                let _ = this.cmd.send(BridgeCmd::RunPluginAction {
                                    id: pid.clone(),
                                    action_id: aid.clone(),
                                    workspace_path: ws.clone(),
                                });
                                cx.notify();
                            }))
                            .child(div().text_xs().text_color(p.text_primary).child(action.title.clone()))
                            .child(div().text_xs().text_color(p.text_muted).child(self.tr("Ação", "Action"))),
                    );
                }
            }
        }
        pop
    }

    fn confirm_transfer(&mut self, cx: &mut Context<Self>) {
        if self.transfer_busy {
            return;
        }
        let sid = {
            let st = self.state.borrow();
            let Some(s) = st.selected() else { return };
            if s.info.turn_active {
                return;
            }
            s.info.session_id.clone()
        };
        let note_raw = self.transfer_note_input.read(cx).text();
        let note = (!note_raw.trim().is_empty()).then(|| note_raw.trim().to_string());
        self.transfer_busy = true;
        let _ = self.cmd.send(BridgeCmd::TransferSession {
            session_id: sid,
            cli: self.transfer_cli.to_string(),
            model: self.transfer_model.clone(),
            effort: self.transfer_effort.clone(),
            note,
        });
        cx.notify();
    }

    fn render_transfer_popover(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let clis: [(&'static str, &'static str); 4] = [
            ("claude", "Claude Code"),
            ("codex", "Codex"),
            ("opencode", "OpenCode"),
            ("antigravity", "Antigravity"),
        ];
        let mut cli_row = div().flex().flex_wrap().gap_1p5();
        for (id, label) in clis {
            let sel = self.transfer_cli == id;
            cli_row = cli_row.child(
                div()
                    .id(SharedString::from(format!("tr-cli-{id}")))
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if sel { p.border_hover } else { p.border_subtle })
                    .bg(if sel { p.bg_surface } else { p.bg_base })
                    .text_xs()
                    .text_color(if sel { p.text_primary } else { p.text_muted })
                    .cursor_pointer()
                    .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.transfer_cli = id;
                        this.transfer_model = None;
                        this.transfer_effort = None;
                        this.ensure_models(id);
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let mut model_col = div().flex().flex_col().gap_0p5().p_1();

        let is_default_model = self.transfer_model.is_none();
        model_col = model_col.child(
            div()
                .id("tr-mod-default")
                .px_2()
                .py_1()
                .rounded(px(5.))
                .cursor_pointer()
                .text_xs()
                .when(is_default_model, |d| d.bg(p.bg_surface).text_color(p.text_primary))
                .when(!is_default_model, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.transfer_model = None;
                    this.transfer_effort = None;
                    cx.notify();
                }))
                .child(self.tr("Padrão da CLI", "CLI default")),
        );

        let mut available_efforts: Vec<String> = Vec::new();
        match self.models_state(self.transfer_cli) {
            ModelsState::Ready(list) => {
                if let Some(sel_id) = &self.transfer_model
                    && let Some(m) = list.iter().find(|m| &m.id == sel_id)
                {
                    available_efforts = m.efforts.clone();
                }
                for (ix, m) in list.iter().enumerate() {
                    let sel = self.transfer_model.as_deref() == Some(m.id.as_str());
                    let mid = m.id.clone();
                    let meff = m.efforts.first().cloned();
                    model_col = model_col.child(
                        div()
                            .id(("tr-mod", ix))
                            .px_2()
                            .py_1()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .when(sel, |d| d.bg(p.bg_surface).text_color(p.text_primary))
                            .when(!sel, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.transfer_model = Some(mid.clone());
                                this.transfer_effort = meff.clone();
                                cx.notify();
                            }))
                            .child(div().min_w_0().uma_linha().child(m.name.clone()))
                            .when(sel, |d| d.child(div().text_color(p.status_idle).child("✓"))),
                    );
                }
            }
            ModelsState::Loading => {
                model_col = model_col.child(div().px_2().py_1().text_xs().text_color(p.text_subtle).child(self.tr("Carregando modelos...", "Loading models...")));
            }
            _ => {}
        }

        let model_box = div()
            .id("tr-model-list")
            .max_h(px(150.))
            .overflow_y_scroll()
            .scrollbar_width(px(4.))
            .rounded(px(6.))
            .bg(p.bg_base)
            .border_1()
            .border_color(p.border_subtle)
            .child(model_col);

        let mut pop_col = div()
            .flex()
            .flex_col()
            .gap_2p5()
            .p_3()
            .child(div().text_xs().text_color(p.text_primary).child(self.tr("Transferir para outro agente", "Transfer to another agent")))
            .child(cli_row)
            .child(model_box);

        if !available_efforts.is_empty() {
            let mut eff_row = div().flex().flex_wrap().gap_1();
            for (ix, eff) in available_efforts.iter().enumerate() {
                let sel = self.transfer_effort.as_deref() == Some(eff.as_str());
                let eff_val = eff.clone();
                eff_row = eff_row.child(
                    div()
                        .id(("tr-eff", ix))
                        .px_2()
                        .py_0p5()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(if sel { p.border_hover } else { p.border_subtle })
                        .bg(if sel { p.bg_surface } else { p.bg_base })
                        .text_xs()
                        .text_color(if sel { p.text_primary } else { p.text_muted })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transfer_effort = Some(eff_val.clone());
                            cx.notify();
                        }))
                        .child(eff.clone()),
                );
            }
            pop_col = pop_col.child(eff_row);
        }

        pop_col = pop_col.child(
            div()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .bg(p.bg_base)
                .border_1()
                .border_color(p.border_subtle)
                .child(self.transfer_note_input.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    div()
                        .id("tr-cancel-btn")
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .text_xs()
                        .text_color(p.text_muted)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.bg_surface))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.popover = Popover::None;
                            cx.notify();
                        }))
                        .child(self.tr("Cancelar", "Cancel")),
                )
                .child(
                    div()
                        .id("tr-confirm-btn")
                        .px_3()
                        .py_1()
                        .rounded(px(6.))
                        .bg(p.text_primary)
                        .text_xs()
                        .text_color(p.bg_base)
                        .when(!self.transfer_busy, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_transfer(cx);
                                }))
                        })
                        .when(self.transfer_busy, |d| d.opacity(0.5))
                        .child(if self.transfer_busy {
                            self.tr("Transferindo...", "Transferring...")
                        } else {
                            self.tr("Transferir", "Transfer")
                        }),
                ),
        );

        div()
            .id("pop-transfer")
            .absolute()
            .top(px(48.))
            .right(px(12.))
            .w(px(330.))
            .max_h(px(460.))
            .overflow_y_scroll()
            .scrollbar_width(px(4.))
            .rounded(px(10.))
            .bg(p.bg_surface_elevated)
            .border_1()
            .border_color(p.border_hover)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(pop_col)
    }

    fn render_stream(
        &self,
        _st: &AppState,
        active_ws: Option<&state::WorkspaceView>,
        selected: Option<&SessionView>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(ws) = active_ws else {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icon("icons/luna.svg", px(28.), p.text_subtle))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text_muted)
                        .child(self.tr("Abra uma pasta para começar", "Open a folder to start")),
                )
                .child(btn_primary("empty-open-folder", self.tr("Abrir pasta", "Open folder"), p).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.open_folder_picker(cx);
                    }),
                ));
        };

        let Some(s) = selected else {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icon("icons/luna.svg", px(28.), p.text_subtle))
                .child(div().text_sm().text_color(p.text_muted).child(ws.info.name.clone()))
                .child(btn_primary("empty-new-session", self.tr("Nova sessao", "New session"), p).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.open_new_session(cx);
                    }),
                ));
        };

        let mut col = div().flex_1().min_h_0().flex().flex_col().items_center().px_5().py_4().gap_3();

        // P5: Bloco recolhido do historico anterior (Plano B)
        if s.plan_b_notice.is_some() || !s.previous_items.is_empty() {
            let sid_prev = s.info.session_id.clone();
            let expanded = s.previous_expanded;
            let model_fallback = s.plan_b_notice.as_ref().is_some_and(|n| n.model_fallback);

            let mut prev_box = div()
                .w_full()
                .max_w(tokens::CHAT_MAX_WIDTH)
                .rounded(px(8.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .child(
                    div()
                        .id("plan-b-toggle")
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .hover(move |st| st.bg(p.bg_surface_elevated))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(sv) = this.state.borrow_mut().sessions.get_mut(&sid_prev) {
                                sv.previous_expanded = !sv.previous_expanded;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(self.tr("Conversa anterior", "Previous conversation")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_subtle)
                                .child(if expanded { "▴" } else { "▾" }),
                        ),
                );

            if expanded {
                let mut inner = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_subtle)
                            .child(self.tr(
                                "A CLI não retomou esta conversa. Esta é uma nova sessão.",
                                "The CLI could not resume this conversation. This is a new session.",
                            )),
                    );
                if model_fallback {
                    inner = inner.child(
                        div()
                            .text_xs()
                            .text_color(p.text_subtle)
                            .child(self.tr(
                                "O modelo ou effort anterior não pôde ser reaplicado; sessão criada no padrão da CLI.",
                                "The previous model or effort could not be reapplied; session created with CLI default.",
                            )),
                    );
                }
                for it in &s.previous_items {
                    inner = inner.child(render_readonly_item(it, &s.commands, p));
                }
                prev_box = prev_box.child(inner);
            }
            col = col.child(prev_box);
        }

        // Stream virtualizado da sessao atual
        if !s.items.is_empty() {
            let list_el = list(
                self.list_state.clone(),
                cx.processor(move |this, idx, window, cx| {
                    let epoch = this.beam_epoch;
                    let win_w = largura_janela(window);
                    let left_w = if is_narrow(win_w) || this.prefs.sidebar_rail { 44.0 } else { 204.0 };
                    let right_w = 44.0 + if !is_narrow(win_w) && this.right_tab.is_some() { this.prefs.right_width } else { 0.0 };
                    let chat_max_w = (win_w - left_w - right_w - 48.0).clamp(240.0, 680.0);
                    let st_b = this.state.borrow();
                    let (item, streaming, tool_group, card) = match st_b.selected() {
                        Some(sv) => {
                            let it = sv.items.get(idx).cloned();
                            let is_tool = it.as_ref().is_some_and(|m: &ChatItem| matches!(m.kind, ItemKind::Tool { .. }));
                            let prev_is_tool = idx > 0
                                && sv.items.get(idx - 1).is_some_and(|m: &ChatItem| matches!(m.kind, ItemKind::Tool { .. }));
                            if is_tool && prev_is_tool {
                                return div().into_any_element();
                            }
                            let group = if is_tool {
                                let end = sv.items[idx..]
                                    .iter()
                                    .position(|m| !matches!(m.kind, ItemKind::Tool { .. }))
                                    .map(|rel| idx + rel)
                                    .unwrap_or(sv.items.len());
                                Some((idx, sv.items[idx..end].to_vec()))
                            } else {
                                None
                            };
                            let streaming = sv.info.turn_active
                                && it.as_ref().is_some_and(|m: &ChatItem| m.kind == ItemKind::Reasoning)
                                && !sv.items[idx + 1..].iter().any(|m| m.kind == ItemKind::Assistant);
                            let card = it.as_ref().and_then(|m| command_card_view::card_do_chat(m, sv, epoch));
                            (it, streaming, group, card)
                        }
                        None => (None, false, None, None),
                    };
                    drop(st_b);
                    if let Some((start_idx, group)) = tool_group
                        && group.len() > 1
                    {
                        return div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(div().w_full().max_w(tokens::CHAT_MAX_WIDTH).child(
                                this.render_tool_group(start_idx, &group, p, cx),
                            ))
                            .into_any_element();
                    }
                    let Some(it) = item else {
                        return div().into_any_element();
                    };
                    // Mensagem de comando conhecido vira card com feixe (P10); o resto segue como antes.
                    let conteudo = match card {
                        Some(c) => div()
                            .w_full()
                            .py_1p5()
                            .child(wrap_copyable_message(
                                idx,
                                &it,
                                true,
                                this.prefs.lang,
                                this.copied_msg.clone(),
                                command_card_view::render_bolha_comando(&c, p),
                                p,
                                cx,
                            ))
                            .into_any_element(),
                        None => render_chat_item(
                            idx,
                            &it,
                            streaming,
                            this.prefs.lang,
                            this.state.clone(),
                            this.copied_msg.clone(),
                            this.text_selection.clone(),
                            this.visual_cache.clone(),
                            (p, chat_max_w),
                            cx,
                        ),
                    };
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(div().w_full().max_w(tokens::CHAT_MAX_WIDTH).child(conteudo))
                        .into_any_element()
                }),
            )
            .flex_1()
            .w_full();
            col = col.child(list_el);
        } else if !s.resuming && !s.is_inactive() {
            col = col.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(cli_badge(&s.info.cli, px(24.), cli_brand_color(&s.info.cli, p.text_muted), p))
                    .child(div().text_sm().text_color(p.text_primary).child(s.title_or_default(self.prefs.lang)))
                    .child(div().text_xs().text_color(p.text_subtle).child(ws.info.name.clone())),
            );
        }

        // P4 / P5 / P6: Avisos de retomada e sessao inativa
        if s.resuming {
            col = col.child(
                div()
                    .w_full()
                    .max_w(tokens::CHAT_MAX_WIDTH)
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_subtle)
                    .text_xs()
                    .text_color(p.text_subtle)
                    .child(self.tr("Retomando...", "Resuming...")),
            );
        } else if s.is_inactive() {
            let sid_res = s.info.session_id.clone();
            let cli_res = s.info.cli.clone();
            let cwd_res = s.info.cwd.clone();
            let ref_res = s.info.session_ref.clone();

            let (title, subtitle, detail, can_restart) = match &s.resume_error {
                Some(err) if err.is_not_installed() => (
                    self.tr("CLI não instalada", "CLI not installed").to_string(),
                    err.program
                        .as_ref()
                        .map(|prog| format!("{}: {prog}", self.tr("Programa não encontrado", "Program not found")))
                        .unwrap_or_else(|| err.message.clone()),
                    None,
                    false,
                ),
                Some(err) if err.is_not_authenticated() => (
                    self.tr("CLI não autenticada", "CLI not signed in").to_string(),
                    err.hint
                        .as_ref()
                        .map(|h| format!("{}: {h}", self.tr("Faça login na própria CLI", "Sign in using the CLI itself")))
                        .unwrap_or_else(|| err.message.clone()),
                    None,
                    true,
                ),
                Some(err) => (
                    self.tr("Sessão inativa", "Inactive session").to_string(),
                    self.tr("Não foi possível retomar esta sessão.", "Could not resume this session.")
                        .to_string(),
                    Some(err.message.clone()),
                    true,
                ),
                None => (
                    self.tr("Sessão inativa", "Inactive session").to_string(),
                    self.tr("Não foi possível retomar esta sessão.", "Could not resume this session.")
                        .to_string(),
                    None,
                    true,
                ),
            };

            let mut notice = div()
                .w_full()
                .max_w(tokens::CHAT_MAX_WIDTH)
                .px_3p5()
                .py_3()
                .rounded(px(8.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_xs().text_color(p.text_muted).child(title))
                        .child(div().min_w_0().uma_linha().text_xs().text_color(p.text_subtle).child(subtitle))
                        .when_some(detail, |d, det| {
                            d.child(div().min_w_0().uma_linha().text_xs().text_color(p.text_subtle).child(det))
                        }),
                );

            if can_restart {
                notice = notice.child(btn_primary("btn-restart-session", self.tr("Reiniciar", "Restart"), p).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(sv) = this.state.borrow_mut().sessions.get_mut(&sid_res) {
                            sv.resuming = true;
                            sv.resume_error = None;
                        }
                        let _ = this.cmd.send(BridgeCmd::ResumeSession {
                            session_id: sid_res.clone(),
                            cli: cli_res.clone(),
                            cwd: cwd_res.clone(),
                            session_ref: ref_res.clone(),
                        });
                        cx.notify();
                    }),
                ));
            }

            col = col.child(notice);
        }

        if !s.info.turn_active && !s.items.is_empty() && !self.git_state.summaries.is_empty() {
            col = col.child(self.render_changes_card(p, cx));
        }

        col
    }

    fn render_changes_card(&self, p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let total_add: usize = self.git_state.summaries.iter().map(|s| s.added).sum();
        let total_del: usize = self.git_state.summaries.iter().map(|s| s.removed).sum();
        let count = self.git_state.summaries.len();
        let is_open = self.changes_card_expanded.unwrap_or(count <= 5);
        let title = if count == 1 {
            "1 arquivo alterado".to_string()
        } else {
            format!("{count} arquivos alterados")
        };

        let mut card = div()
            .w_full()
            .max_w(tokens::CHAT_MAX_WIDTH)
            .mt_2()
            .rounded(px(8.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden()
            .child(
                div()
                    .id("changes-card-toggle")
                    .px_3()
                    .py_2()
                    .when(is_open, |d| d.border_b_1().border_color(p.border_subtle))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface_elevated))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let cur = this.changes_card_expanded.unwrap_or(count <= 5);
                        this.changes_card_expanded = Some(!cur);
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(p.text_subtle).child(if is_open { "▾" } else { "▸" }))
                            .child(div().text_color(p.text_muted).child(title))
                            .when(total_add > 0, |d| {
                                d.child(div().text_color(p.status_idle).child(format!("+{total_add}")))
                            })
                            .when(total_del > 0, |d| {
                                d.child(div().text_color(p.status_error).child(format!("-{total_del}")))
                            })
                            .when(!self.git_state.is_repo, |d| {
                                d.child(div().text_color(p.text_subtle).child("Snapshot local"))
                            }),
                    )
                    .child(div().text_color(p.text_subtle).child(if is_open {
                        self.tr("Recolher", "Collapse")
                    } else {
                        self.tr("Expandir", "Expand")
                    })),
            );

        if is_open {
            let mut body = div().id("changes-card-body").max_h(px(220.)).overflow_y_scroll();
            for (idx, item) in self.git_state.summaries.iter().enumerate() {
                let expanded = self.expanded_changes.contains(&item.rel_path);
                let rel_toggle = item.rel_path.clone();
                let row = div()
                    .id(("chg-row", idx))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .text_xs()
                    .hover(move |s| s.bg(p.bg_surface_elevated))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_changes.remove(&rel_toggle) {
                            this.expanded_changes.insert(rel_toggle.clone());
                            if let Some(job) = this.git_state.summary_job(&rel_toggle) {
                                this.inicia_diff_git(job, cx);
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(div().text_color(p.text_subtle).child(if expanded { "▾" } else { "▸" }))
                            .child(div().flex_none().text_color(p.text_primary).child(item.name.clone()))
                            .child(div().min_w_0().uma_linha().text_color(p.text_subtle).child(item.rel_path.clone())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when(item.added > 0, |d| {
                                d.child(div().text_color(p.status_idle).child(format!("+{}", item.added)))
                            })
                            .when(item.removed > 0, |d| {
                                d.child(div().text_color(p.status_error).child(format!("-{}", item.removed)))
                            }),
                    );
                body = body.child(row);

                if expanded && !item.diff_lines.is_empty() {
                    body = body.child(diff_view::render_diff_lines(
                        format!("chg-diff-{idx}"),
                        &item.diff_lines,
                        px(180.),
                        p,
                    ));
                }
            }
            card = card.child(body);
        }

        div().w_full().flex().justify_center().child(card)
    }

    fn render_tool_group(&self, start_idx: usize, group: &[ChatItem], p: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let group_id = group.first().map(|g| g.id.clone()).unwrap_or_default();
        let expanded = self.expanded_tool_groups.contains(&group_id);
        let any_running = group.iter().any(|it| matches!(&it.kind, ItemKind::Tool { status, .. } if status == "running"));

        let mut counts: HashMap<&str, usize> = HashMap::new();
        for it in group {
            if let ItemKind::Tool { name, .. } = &it.kind {
                *counts.entry(name.as_str()).or_insert(0) += 1;
            }
        }
        let mut summary_parts: Vec<String> = counts.into_iter().map(|(k, v)| format!("{v} {k}")).collect();
        summary_parts.sort();
        let summary = summary_parts.join(" · ");

        let title = if any_running {
            format!("Executando ações ({})...", group.len())
        } else {
            format!("{} ações concluídas", group.len())
        };

        let gid_click = group_id.clone();
        let head = div()
            .id(("tool-grp", start_idx))
            .w_full()
            .px_2p5()
            .py_1p5()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .hover(move |s| s.bg(p.bg_surface_elevated))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded_tool_groups.remove(&gid_click) {
                    this.expanded_tool_groups.insert(gid_click.clone());
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(div().text_color(p.text_subtle).child(if expanded { "▾" } else { "▸" }))
                    .child(div().flex_none().text_color(p.text_primary).child(title))
                    .child(div().min_w_0().uma_linha().text_color(p.text_subtle).child(summary)),
            )
            .child(if any_running {
                div().flex_none().size(px(6.)).rounded_full().bg(p.status_working).into_any_element()
            } else {
                div().flex_none().text_color(p.status_idle).child("✓").into_any_element()
            });

        let mut box_div = div()
            .w_full()
            .my_1()
            .rounded(px(7.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden()
            .child(head);

        if expanded {
            let mut list = div()
                .w_full()
                .border_t_1()
                .border_color(p.border_subtle)
                .bg(p.bg_code_block)
                .p_1p5()
                .flex()
                .flex_col()
                .gap_0p5();
            for (offset, it) in group.iter().enumerate() {
                if let ItemKind::Tool { name, status } = &it.kind {
                    let brief = summarize_tool_detail(&it.detail);
                    let row_idx = start_idx + offset;
                    let state_ref = self.state.clone();
                    let st_col = if status == "completed" { p.status_idle } else { p.text_subtle };
                    list = list.child(
                        div()
                            .id(("tool-grp-item", row_idx))
                            .w_full()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .hover(move |s| s.bg(p.bg_surface))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if let Some(s) = state_ref.borrow_mut().selected_mut()
                                    && let Some(item) = s.items.get_mut(row_idx)
                                {
                                    item.expanded = !item.expanded;
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(div().flex_none().text_color(p.text_muted).child(name.clone()))
                                    .child(div().min_w_0().uma_linha().text_color(p.text_subtle).child(brief)),
                            )
                            .child(div().flex_none().text_color(st_col).child(status.clone())),
                    );
                    if it.expanded && !it.text.is_empty() {
                        list = list.child(
                            div()
                                .px_2p5()
                                .py_1()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(it.text.clone()),
                        );
                    }
                }
            }
            box_div = box_div.child(list);
        }

        div().w_full().py_1().child(box_div)
    }

    fn render_dock(&self, selected: Option<&SessionView>, p: Palette, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::Div {
        let mut dock_inner = div().w_full().max_w(tokens::CHAT_MAX_WIDTH).flex().flex_col().gap_2();

        if let Some(s) = selected
            && !s.queued_prompts.is_empty()
        {
            let q_len = s.queued_prompts.len();
            let q_sid = s.info.session_id.clone();
            let q_active = s.info.turn_active;
            let mut q_box = div()
                .rounded(px(8.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.text_subtle)
                        .child(format!("{} ({q_len})", self.tr("Na fila", "Queued"))),
                );
            for (qi, q_text) in s.queued_prompts.iter().enumerate() {
                let sid_now = q_sid.clone();
                let sid_rm = q_sid.clone();
                q_box = q_box.child(
                    div()
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .bg(p.bg_surface_elevated)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_xs()
                        .child(div().flex_1().min_w_0().uma_linha().text_color(p.text_primary).child(q_text.clone()))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id(("q-send-now", qi))
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(5.))
                                        .border_1()
                                        .border_color(p.border_hover)
                                        .text_size(px(11.))
                                        .text_color(p.text_bold_accent)
                                        .cursor_pointer()
                                        .hover(move |st| st.bg(p.bg_surface))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            {
                                                let mut st = this.state.borrow_mut();
                                                if let Some(sv) = st.sessions.get_mut(&sid_now)
                                                    && let Some(msg) = sv.remove_queued(qi)
                                                {
                                                    sv.send_now_pending = Some(msg);
                                                }
                                            }
                                            if q_active {
                                                let _ = this.cmd.send(BridgeCmd::Interrupt { session_id: sid_now.clone() });
                                            } else {
                                                // Envio do proprio usuario: vai ao fim, mesmo com a rolagem pausada.
                                                this.seguir_fim.borrow_mut().ao_reposicionar();
                                                this.dispatch_next_queued(&sid_now, cx);
                                            }
                                            cx.notify();
                                        }))
                                        .child(self.tr("Enviar agora", "Send now")),
                                )
                                .child(
                                    div()
                                        .id(("q-rm", qi))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(5.))
                                        .text_size(px(11.))
                                        .text_color(p.text_subtle)
                                        .cursor_pointer()
                                        .hover(move |st| st.text_color(p.status_error))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(sv) = this.state.borrow_mut().sessions.get_mut(&sid_rm) {
                                                sv.remove_queued(qi);
                                            }
                                            cx.notify();
                                        }))
                                        .child("✕"),
                                ),
                        ),
                );
            }
            dock_inner = dock_inner.child(q_box);
        }

        if let Some(s) = selected
            && let Some(pq) = &s.info.pending_question
            && !pq.questions.is_empty()
        {
            dock_inner = dock_inner.child(self.render_question_card(
                &s.info.session_id,
                pq.id.clone(),
                pq.questions.clone(),
                p,
                window,
                cx,
            ));
        } else if let Some(s) = selected
            && let Some(pm) = &s.info.pending_permission
        {
            let sid_a = s.info.session_id.clone();
            let sid_d = s.info.session_id.clone();
            let pid_a = pm.id.clone();
            let pid_d = pm.id.clone();
            dock_inner = dock_inner.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2p5()
                    .rounded(px(8.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.perm_border)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().text_color(p.allow_all_text).child(pm.tool.clone()))
                            .child(div().min_w_0().uma_linha().text_xs().text_color(p.text_muted).child(pm.detail.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .flex_none()
                            .child(btn_ghost("perm-deny", self.tr("Negar", "Deny"), true, p).on_click(cx.listener(
                                move |this, _, _, _| {
                                    let _ = this.cmd.send(BridgeCmd::RespondPermission {
                                        session_id: sid_d.clone(),
                                        id: pid_d.clone(),
                                        decision: Decision::Deny,
                                    });
                                },
                            )))
                            .child(btn_primary("perm-allow", self.tr("Permitir", "Allow"), p).on_click(cx.listener(
                                move |this, _, _, _| {
                                    let _ = this.cmd.send(BridgeCmd::RespondPermission {
                                        session_id: sid_a.clone(),
                                        id: pid_a.clone(),
                                        decision: Decision::Approve,
                                    });
                                },
                            ))),
                    ),
            );
        }

        let Some(s) = selected else {
            return div();
        };

        let sid = s.info.session_id.clone();
        let current_cli = s.info.cli.clone();
        let turn_active = s.info.turn_active;
        let disabled = s.is_inactive() || s.resuming;
        let allow_all = s.is_allow_all();
        let m_state = self.models_state(&current_cli);
        let selected_model: Option<&ModelInfo> = m_state.find_model(s.info.model.as_deref());

        let model_label = match m_state {
            ModelsState::Loading => self.tr("Carregando modelos...", "Loading models...").to_string(),
            ModelsState::Error(e) if e.is_not_authenticated() => {
                self.tr("CLI não autenticada", "CLI not signed in").to_string()
            }
            ModelsState::Error(_) => self.tr("Modelos indisponíveis", "Models unavailable").to_string(),
            ModelsState::Ready(_) => selected_model
                .map(|m| m.name.clone())
                .or_else(|| s.info.model.clone())
                .unwrap_or_else(|| "-".into()),
        };

        // Balao de Modelo (P3)
        let mut model_wrap = div().relative().child(
            div()
                .id("btn-model")
                .flex()
                .items_center()
                .max_w(px(190.))
                .px_2()
                .py_0p5()
                .rounded(px(6.))
                .bg(p.bg_base)
                .border_1()
                .border_color(if self.popover == Popover::Model { p.border_hover } else { p.border_subtle })
                .text_xs()
                .text_color(if disabled || turn_active { p.text_subtle } else { p.text_muted })
                .when(!disabled && !turn_active, |d| {
                    d.cursor_pointer()
                        .hover(move |st| st.border_color(p.border_hover).text_color(p.text_primary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            if this.popover == Popover::Model {
                                this.popover = Popover::None;
                            } else {
                                let cli = this.state.borrow().selected().map(|s| s.info.cli.clone());
                                if let Some(cli) = cli {
                                    this.ensure_models(&cli);
                                }
                                this.popover = Popover::Model;
                            }
                            cx.notify();
                        }))
                })
                .child(uma_linha(div().min_w_0()).child(model_label))
                .child(div().flex_none().child(" ▾")),
        );

        if self.popover == Popover::Model && !disabled && !turn_active {
            let mut pop_body = div()
                .id("pop-model")
                .absolute()
                .bottom(px(30.))
                .left_0()
                .w(px(270.))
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
                );

            match m_state {
                ModelsState::Loading => {
                    pop_body = pop_body.child(
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(p.text_subtle)
                            .child(self.tr("Carregando modelos...", "Loading models...")),
                    );
                }
                ModelsState::Error(err) => {
                    let cli_retry = current_cli.clone();
                    let msg = if err.is_not_authenticated() {
                        err.hint
                            .as_ref()
                            .map(|h| format!("{}: {h}", self.tr("Faça login na própria CLI", "Sign in using the CLI itself")))
                            .unwrap_or_else(|| self.tr("CLI não autenticada", "CLI not signed in").to_string())
                    } else {
                        self.tr("Modelos indisponíveis", "Models unavailable").to_string()
                    };
                    pop_body = pop_body.child(
                        div()
                            .p_2p5()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_xs().text_color(p.text_muted).child(msg))
                            .child(btn_ghost("retry-models", self.tr("Tentar de novo", "Try again"), false, p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.models.insert(cli_retry.clone(), ModelsState::Loading);
                                    let _ = this.cmd.send(BridgeCmd::LoadModels {
                                        cli: cli_retry.clone(),
                                        refresh: true,
                                    });
                                    cx.notify();
                                }),
                            )),
                    );
                }
                ModelsState::Ready(list) => {
                    let mut list_col = div().flex().flex_col().gap_0p5().p_1();
                    for (mi, m) in list.iter().enumerate() {
                        let is_act = selected_model.is_some_and(|cur| cur.id == m.id);
                        let m_id = m.id.clone();
                        let m_efforts = m.efforts.clone();
                        let sid_set = sid.clone();
                        let is_default = m.default;
                        list_col = list_col.child(
                            div()
                                .id(("model-opt", mi))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(5.))
                                .text_xs()
                                .text_color(if is_act { p.text_primary } else { p.text_muted })
                                .cursor_pointer()
                                .hover(move |st| st.bg(p.bg_surface).text_color(p.text_primary))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let next_effort = {
                                        let mut st = this.state.borrow_mut();
                                        if let Some(sv) = st.sessions.get_mut(&sid_set) {
                                            let kept = sv
                                                .info
                                                .effort
                                                .as_ref()
                                                .filter(|e| m_efforts.contains(e))
                                                .cloned();
                                            sv.info.model = Some(m_id.clone());
                                            sv.info.effort = kept.clone();
                                            kept
                                        } else {
                                            None
                                        }
                                    };
                                    let _ = this.cmd.send(BridgeCmd::SetModel {
                                        session_id: sid_set.clone(),
                                        model: m_id.clone(),
                                        effort: next_effort,
                                    });
                                    this.popover = Popover::None;
                                    cx.notify();
                                }))
                                .child(uma_linha(div().flex_1().min_w_0()).child(m.name.clone()))
                                .when(is_default, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(10.))
                                            .text_color(p.text_subtle)
                                            .child(self.tr("padrão", "default")),
                                    )
                                })
                                .child(if is_act { "✓" } else { "" }),
                        );
                    }
                    pop_body = pop_body.child(div().id("pop-model-scroll").max_h(px(210.)).overflow_y_scroll().child(list_col));
                }
            }
            model_wrap = model_wrap.child(pop_body);
        }

        // Balao de Effort (P3: somente se o modelo escolhido tem `efforts` nao vazio)
        let efforts_list = selected_model.map(|m| m.efforts.as_slice()).unwrap_or(&[]);
        let mut effort_wrap = Option::<gpui::Div>::None;
        if !efforts_list.is_empty() {
            let current_effort = s
                .info
                .effort
                .clone()
                .filter(|e| efforts_list.iter().any(|x| x == e));
            let effort_label = current_effort
                .as_deref()
                .unwrap_or(self.tr("padrão", "default"));

            let mut ew = div().relative().child(
                div()
                    .id("btn-effort")
                    .px_2()
                    .py_0p5()
                    .rounded(px(6.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(if self.popover == Popover::Effort { p.border_hover } else { p.border_subtle })
                    .text_xs()
                    .text_color(if disabled || turn_active { p.text_subtle } else { p.text_muted })
                    .when(!disabled && !turn_active, |d| {
                        d.cursor_pointer()
                            .hover(move |st| st.border_color(p.border_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.popover = if this.popover == Popover::Effort { Popover::None } else { Popover::Effort };
                                cx.notify();
                            }))
                    })
                    .child(format!("Effort: {effort_label} ▾")),
            );

            if self.popover == Popover::Effort && !disabled && !turn_active {
                let model_id = selected_model.map(|m| m.id.clone()).unwrap_or_default();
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
                for (ei, e) in efforts_list.iter().enumerate() {
                    let is_act = current_effort.as_deref() == Some(e.as_str());
                    let eff_val = e.clone();
                    let sid_eff = sid.clone();
                    let mid_eff = model_id.clone();
                    pop = pop.child(
                        div()
                            .id(("effort-opt", ei))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(5.))
                            .text_xs()
                            .text_color(if is_act { p.text_primary } else { p.text_muted })
                            .cursor_pointer()
                            .hover(move |st| st.bg(p.bg_surface).text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(sv) = this.state.borrow_mut().sessions.get_mut(&sid_eff) {
                                    sv.info.effort = Some(eff_val.clone());
                                }
                                let _ = this.cmd.send(BridgeCmd::SetModel {
                                    session_id: sid_eff.clone(),
                                    model: mid_eff.clone(),
                                    effort: Some(eff_val.clone()),
                                });
                                this.popover = Popover::None;
                                cx.notify();
                            }))
                            .child(e.clone())
                            .child(if is_act { "✓" } else { "" }),
                    );
                }
                ew = ew.child(pop);
            }
            effort_wrap = Some(ew);
        }

        let sid_perm = sid.clone();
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
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .hover(move |st| st.border_color(p.border_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next_mode = {
                            let mut st = this.state.borrow_mut();
                            let Some(sv) = st.sessions.get_mut(&sid_perm) else { return };
                            let m = if sv.is_allow_all() { "ask" } else { "allow_all" };
                            sv.info.permission_mode = m.into();
                            m.to_string()
                        };
                        let _ = this.cmd.send(BridgeCmd::SetPermissionMode {
                            session_id: sid_perm.clone(),
                            mode: next_mode,
                        });
                        cx.notify();
                    }))
            })
            .child(icon("icons/shield.svg", px(12.), if allow_all { p.allow_all_text } else { p.text_muted }))
            .child(if allow_all {
                self.tr("Permitir tudo", "Allow all")
            } else {
                self.tr("Pedir aprovacao", "Ask approval")
            });

        let (ctx_used, ctx_limit) = selected
            .map(|s| (s.context_used, s.context_limit))
            .unwrap_or((0, 200_000));

        // Menu «/» e card (P9, P10): o modo do campo acompanha o estado a cada render.
        self.sincroniza_slash(cx);
        let texto_campo = self.composer.read(cx).text();
        let card = self.slash.card.clone();

        // Enviar (P8): fica na linha de controles, circulo de 28 px; habilitado com texto ou card.
        let can_send = !disabled && slash_menu::pode_enviar(card.as_deref(), &texto_campo);
        let send_btn = div()
            .id("btn-send")
            .flex_none()
            .size(px(28.))
            .rounded(px(14.))
            .bg(if can_send { p.text_primary } else { p.bg_surface_elevated })
            .flex()
            .items_center()
            .justify_center()
            .when(can_send, |d| {
                d.cursor_pointer()
                    .hover(|st| st.opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| this.send_composer(cx)))
            })
            .child(icon(
                "icons/send.svg",
                px(14.),
                if can_send { p.text_primary_fg } else { p.text_subtle },
            ));

        let interrupt_btn = turn_active.then(|| {
            let sid_int = sid.clone();
            div()
                .id("btn-interrupt")
                .flex_none()
                .size(px(28.))
                .rounded(px(14.))
                .bg(rgba(0xEF444424))
                .border_1()
                .border_color(p.status_error)
                .text_xs()
                .text_color(p.status_error)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(git_view::dica(self.tr("Interromper", "Stop"), p))
                .hover(move |s| s.bg(rgba(0xEF444438)))
                .on_click(cx.listener(move |this, _, _, _| {
                    let _ = this.cmd.send(BridgeCmd::Interrupt { session_id: sid_int.clone() });
                }))
                .child("■")
        });

        let mut context_wrap = div().relative().child(
            div()
                .id("btn-context")
                .px_1()
                .py_0p5()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |st| st.bg(p.bg_surface_elevated))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.popover = if this.popover == Popover::Context {
                        Popover::None
                    } else {
                        Popover::Context
                    };
                    cx.notify();
                }))
                .child(render_context_ring(ctx_used, ctx_limit, p)),
        );
        if self.popover == Popover::Context {
            let ratio = if ctx_limit > 0 {
                (ctx_used as f32 / ctx_limit as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct = (ratio * 100.0).round() as u64;
            let bar_col: gpui::Rgba = if ratio >= 0.9 {
                p.status_error.into()
            } else if ratio >= 0.75 {
                p.status_permission.into()
            } else {
                p.text_primary.into()
            };
            let summary = if ctx_used == 0 {
                self.tr("Sem dados ainda", "No data yet").to_string()
            } else {
                format!("{} / {} · {}%", format_tokens(ctx_used), format_tokens(ctx_limit), pct)
            };
            context_wrap = context_wrap.child(
                div()
                    .id("pop-context")
                    .absolute()
                    .bottom(px(30.))
                    .left_0()
                    .w(px(210.))
                    .p_2p5()
                    .rounded(px(8.))
                    .bg(p.bg_surface_elevated)
                    .border_1()
                    .border_color(p.border_hover)
                    .shadow(vec![tokens::sombra_popover()])
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(self.tr("Contexto", "Context")),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(p.bg_base)
                            .border_1()
                            .border_color(p.border_subtle)
                            .overflow_hidden()
                            .when(ratio > 0.0, |d| {
                                d.child(div().h_full().w(gpui::relative(ratio)).rounded_full().bg(bar_col))
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if ctx_used == 0 { p.text_subtle } else { p.text_muted })
                            .child(summary),
                    ),
            );
        }

        // Card acima do campo, dentro da caixa (P10); menu acima da caixa, com a largura dela (P9).
        let card_el = card.as_deref().map(|nome| self.render_card_comando(nome, p, cx));
        let menu = self.slash_visivel(&texto_campo).then(|| self.render_slash_menu(&texto_campo, p, cx));

        let composer_box = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2p5()
            .rounded(px(10.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .when(disabled, |d| d.opacity(0.55))
            .when_some(card_el, |d, el| d.child(el))
            .child(div().w_full().min_w_0().child(self.composer.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_1p5()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(model_wrap)
                            .children(effort_wrap)
                            .child(context_wrap),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(perm_toggle)
                            .children(interrupt_btn)
                            .child(send_btn),
                    ),
            );

        // Caixa e menu num bloco relativo: o menu fica acima da caixa sem empurrar o chat.
        let composer_bloco = div().relative().w_full().when_some(menu, |d, m| d.child(m)).child(composer_box);
        dock_inner = dock_inner.child(composer_bloco);

        div()
            .flex()
            .justify_center()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(p.border_subtle)
            .bg(p.bg_base)
            .child(dock_inner)
    }

    /// Sincroniza o campo de "Outro..." com a sessão exibida: guarda o texto da que sai e carrega o da que entra.
    /// Chamado após cada mensagem do daemon e após trocar de sessão/workspace pela UI (nunca dentro de `render`).
    fn sync_question_input(&mut self, cx: &mut Context<Self>) {
        let para = self.state.borrow().selected_session_id().map(str::to_string);
        if para == self.question_input_sid {
            return;
        }
        let vivo = self.question_other_input.read(cx).text();
        let texto = self.question_states.borrow_mut().troca_sessao(self.question_input_sid.as_deref(), &vivo, para.as_deref());
        self.question_other_input.update(cx, |t, cx| t.set_text(&texto, cx));
        self.question_input_sid = para;
    }

    /// `question_id` é o `id` do `question_requested` (`question.respond`). Só a pergunta estruturada abre o card.
    fn render_question_card(
        &self,
        session_id: &str,
        question_id: String,
        questions: Vec<QuestionItem>,
        p: Palette,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let q_key = chave_da_pergunta(&question_id);
        let total = questions.len();
        let (step, other_active, can_submit, q_cur, opts_selected) = {
            let mut states = self.question_states.borrow_mut();
            let qs = states.para(session_id, &q_key);
            if qs.step >= total {
                qs.step = 0;
            }
            let step = qs.step;
            let q = &questions[step];
            let cur_other = self.question_other_input.read(cx).text();
            let can_submit = qs.answer_for_step(q, step, &cur_other).is_some();
            let opts_sel: Vec<bool> = (0..q.options.len()).map(|oi| qs.is_option_selected(step, oi, q.multi_select)).collect();
            (step, qs.is_other_active(step), can_submit, q.clone(), opts_sel)
        };

        let badge = if q_cur.header.is_empty() {
            self.tr("Pergunta", "Question").to_string()
        } else {
            q_cur.header.clone()
        };

        let sid_skip = session_id.to_string();
        let qid_skip = question_id.clone();

        // Cabeçalho fixo (flex_none): o badge trunca em 1 linha dentro de 180 px; contador e Ignorar não encolhem.
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(
                        uma_linha(
                            div()
                                .max_w(px(180.))
                                .min_w_0()
                                .px_2()
                                .py_0p5()
                                .rounded(px(5.))
                                .bg(p.allow_all_bg)
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.allow_all_text),
                        )
                        .child(badge),
                    )
                    .when(total > 1, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(p.text_subtle)
                                .child(format!("{} / {}", step + 1, total)),
                        )
                    }),
            )
            .child(
                div()
                    .id("q-skip")
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded(px(5.))
                    .text_size(px(11.))
                    .text_color(p.text_subtle)
                    .cursor_pointer()
                    .hover(move |st| st.bg(p.bg_surface_elevated).text_color(p.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // Envio em curso: o segundo clique é ignorado. O estado só sai com `question_resolved`.
                        if !this.question_states.borrow_mut().marca_envio(&sid_skip, &chave_da_pergunta(&qid_skip)) {
                            return;
                        }
                        let _ = this.cmd.send(BridgeCmd::RespondQuestion {
                            session_id: sid_skip.clone(),
                            id: qid_skip.clone(),
                            outcome: QuestionRespondOutcome::Dismissed,
                            answers: Vec::new(),
                        });
                        cx.notify();
                    }))
                    .child(self.tr("Ignorar", "Skip")),
            );

        let mut card = div()
            .rounded(px(10.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.perm_border)
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .line_clamp(6)
                    .child(q_cur.question.clone()),
            );

        let is_last = step + 1 >= total;
        let mut opts_col = div().flex().flex_col().gap_1p5();
        for (oi, opt) in q_cur.options.iter().enumerate() {
            let sel = opts_selected[oi];
            let multi = q_cur.multi_select;
            let (sid_o, qid_o, key_o, qs_o) = (session_id.to_string(), question_id.clone(), q_key.clone(), questions.clone());
            let opt_label_click = opt.label.clone();
            let marker = if multi {
                if sel { "☑" } else { "☐" }
            } else if sel {
                "●"
            } else {
                "○"
            };
            opts_col = opts_col.child(
                div()
                    .id(("q-opt", oi))
                    .flex()
                    .items_start()
                    .gap_2()
                    .px_2p5()
                    .py_2()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if sel { p.perm_border } else { p.border_subtle })
                    .bg(if sel { p.allow_all_bg } else { p.bg_surface_elevated })
                    .cursor_pointer()
                    .hover(move |st| st.border_color(p.border_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let is_other = matches!(
                            opt_label_click.trim().trim_end_matches('.').to_ascii_lowercase().as_str(),
                            "outro" | "other"
                        );
                        if is_other {
                            this.question_states.borrow_mut().para(&sid_o, &key_o).select_other(step, multi);
                            let fh = this.question_other_input.read(cx).focus_handle(cx);
                            window.focus(&fh);
                            cx.notify();
                            return;
                        }
                        this.question_states.borrow_mut().para(&sid_o, &key_o).toggle_option(step, oi, multi);
                        if !multi {
                            this.advance_or_submit_question(&sid_o, &qid_o, &key_o, &qs_o, is_last, cx);
                            return;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if sel { p.allow_all_text } else { p.text_subtle })
                            .child(marker),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(p.text_primary)
                                    .line_clamp(2)
                                    .child(opt.label.clone()),
                            )
                            .when(!opt.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .line_clamp(3)
                                        .child(opt.description.clone()),
                                )
                            }),
                    ),
            );
        }

        let multi_other = q_cur.multi_select;
        let (sid_other, key_other) = (session_id.to_string(), q_key.clone());
        let other_marker = if multi_other {
            if other_active { "☑" } else { "☐" }
        } else if other_active {
            "●"
        } else {
            "○"
        };
        opts_col = opts_col.child(
            div()
                .id("q-opt-other")
                .flex()
                .items_center()
                .gap_2()
                .px_2p5()
                .py_1p5()
                .rounded(px(7.))
                .border_1()
                .border_color(if other_active { p.perm_border } else { p.border_subtle })
                .bg(if other_active { p.allow_all_bg } else { p.bg_surface_elevated })
                .cursor_pointer()
                .hover(move |st| st.border_color(p.border_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.question_states.borrow_mut().para(&sid_other, &key_other).select_other(step, multi_other);
                    let fh = this.question_other_input.read(cx).focus_handle(cx);
                    window.focus(&fh);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(if other_active { p.allow_all_text } else { p.text_subtle })
                        .child(other_marker),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_muted)
                        .child(self.tr("Outro...", "Other...")),
                ),
        );

        let (other_pct, other_busy) = {
            let mut anim = self.question_other_anim.borrow_mut();
            anim.set_target(if other_active { 100.0 } else { 0.0 });
            anim.step()
        };
        if other_busy {
            window.request_animation_frame();
        }
        let other_frac = (other_pct / 100.0).clamp(0.0, 1.0);
        if other_frac > 0.01 {
            opts_col = opts_col.child(
                div()
                    .h(px(38.0 * other_frac))
                    .opacity(other_frac)
                    .overflow_hidden()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(7.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_hover)
                    .child(self.question_other_input.clone()),
            );
        }

        // Lista de opções + "Outro..." + campo: até 320 px, com rolagem. Fora dela ficam cabeçalho e rodapé.
        card = card.child(div().id("q-opts-scroll").max_h(px(320.)).overflow_y_scroll().child(opts_col));

        let sid_sub = session_id.to_string();
        let qid_sub = question_id;
        let key_sub = q_key;
        let qs_all = questions;
        let show_submit = q_cur.multi_select || other_active;

        let mut footer = div().flex_none().flex().items_center().justify_between().pt_1();
        if step > 0 {
            let (sid_back, key_back) = (sid_sub.clone(), key_sub.clone());
            footer = footer.child(btn_ghost("q-back", self.tr("Voltar", "Back"), true, p).on_click(cx.listener(
                move |this, _, _, cx| {
                    let cur_other = this.question_other_input.read(cx).text();
                    let prev_other = this.question_states.borrow_mut().para(&sid_back, &key_back).prev_step(&cur_other);
                    this.question_other_input.update(cx, |t, cx| t.set_text(&prev_other, cx));
                    cx.notify();
                },
            )));
        } else if show_submit {
            footer = footer.child(div());
        }

        let action_label = if is_last {
            self.tr("Enviar resposta", "Submit answer")
        } else {
            self.tr("Próxima", "Next")
        };

        if show_submit {
            footer = footer.child(
                div()
                    .id("q-submit")
                    .flex_none()
                    .whitespace_nowrap()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .bg(if can_submit { p.text_primary } else { p.bg_surface_elevated })
                    .text_color(if can_submit { p.text_primary_fg } else { p.text_subtle })
                    .when(can_submit, |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !can_submit {
                            return;
                        }
                        this.advance_or_submit_question(&sid_sub, &qid_sub, &key_sub, &qs_all, is_last, cx);
                    }))
                    .child(action_label),
            );
        }

        if step > 0 || show_submit {
            card.child(footer)
        } else {
            card
        }
    }

    fn submit_question_other(&mut self, text: String, cx: &mut Context<Self>) {
        let pending = {
            let st = self.state.borrow();
            let Some(s) = st.selected() else { return };
            let Some(ref pq) = s.info.pending_question else { return };
            (s.info.session_id.clone(), pq.id.clone(), pq.questions.clone())
        };
        let (sid, qid, qs_all) = pending;
        if qs_all.is_empty() {
            return;
        }
        let q_key = chave_da_pergunta(&qid);
        let total = qs_all.len();
        let (is_last, can_submit) = {
            let mut states = self.question_states.borrow_mut();
            let qs = states.para(&sid, &q_key);
            if qs.step >= total {
                qs.step = 0;
            }
            let step = qs.step;
            let is_last = step + 1 >= total;
            let can_submit = qs.answer_for_step(&qs_all[step], step, &text).is_some();
            (is_last, can_submit)
        };
        self.question_other_input.update(cx, |t, cx| t.set_text(&text, cx));
        if can_submit {
            self.advance_or_submit_question(&sid, &qid, &q_key, &qs_all, is_last, cx);
        } else {
            cx.notify();
        }
    }

    fn advance_or_submit_question(
        &mut self,
        sid: &str,
        qid: &str,
        q_key: &str,
        qs_all: &[QuestionItem],
        is_last: bool,
        cx: &mut Context<Self>,
    ) {
        let cur_other = self.question_other_input.read(cx).text();
        if !is_last {
            let next_other = self.question_states.borrow_mut().para(sid, q_key).next_step(&cur_other);
            self.question_other_input.update(cx, |t, cx| t.set_text(&next_other, cx));
            cx.notify();
            return;
        }
        // Envio em curso: o segundo clique é ignorado. Respostas ficam até `question_resolved` ou erro.
        if !self.question_states.borrow_mut().marca_envio(sid, q_key) {
            return;
        }
        let answers = self.question_states.borrow_mut().para(sid, q_key).build_answers(qs_all, &cur_other);
        let _ = self.cmd.send(BridgeCmd::RespondQuestion {
            session_id: sid.to_string(),
            id: qid.to_string(),
            outcome: QuestionRespondOutcome::Answered,
            answers,
        });
        cx.notify();
    }

    fn render_modal(&self, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        match &self.modal {
            Modal::None => None,
            Modal::NewSession => {
                let mut pills = div().flex().flex_col().gap_1p5();
                for cli in CLIS {
                    let active = self.new_cli == cli;
                    let not_installed = self.models_state(cli).is_not_installed();
                    let c_col = if not_installed {
                        p.text_subtle
                    } else {
                        cli_brand_color(cli, p.text_primary)
                    };
                    pills = pills.child(
                        div()
                            .id(SharedString::from(format!("pick-{cli}")))
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .border_1()
                            .when(not_installed, |d| d.bg(p.bg_base).border_color(p.border_subtle).text_color(p.text_subtle).opacity(0.65))
                            .when(!not_installed && active, |d| {
                                d.bg(p.bg_surface_elevated)
                                    .border_color(p.text_primary)
                                    .text_color(p.text_primary)
                                    .cursor_pointer()
                            })
                            .when(!not_installed && !active, |d| {
                                d.bg(p.bg_base)
                                    .border_color(p.border_subtle)
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .hover(move |s| s.border_color(p.border_hover).text_color(p.text_primary))
                            })
                            .when(!not_installed, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    this.start_new_session(cli, cx);
                                }))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(cli_badge(cli, px(13.), c_col, p))
                                    .child(cli_display_name(cli)),
                            )
                            .when(not_installed, |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_subtle)
                                        .child(self.tr("Não instalada", "Not installed")),
                                )
                            }),
                    );
                }

                let active_ws_name = self
                    .state
                    .borrow()
                    .active_workspace()
                    .map(|w| w.info.name.clone())
                    .unwrap_or_default();

                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_3p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(format!("{} · {active_ws_name}", self.tr("CLI do agente", "Agent CLI"))),
                    )
                    .child(pills);

                if self.creating_session {
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(format!("{} ({})...", self.tr("Iniciando sessão", "Starting session"), cli_display_name(self.new_cli))),
                    );
                }

                if let Some(err) = &self.new_session_error {
                    let (t, d) = if err.is_not_authenticated() {
                        (
                            self.tr("CLI não autenticada", "CLI not signed in").to_string(),
                            err.hint
                                .as_ref()
                                .map(|h| format!("{}: {h}", self.tr("Faça login na própria CLI", "Sign in using the CLI itself")))
                                .unwrap_or_else(|| err.message.clone()),
                        )
                    } else if err.is_not_installed() {
                        (
                            self.tr("CLI não instalada", "CLI not installed").to_string(),
                            err.program
                                .as_ref()
                                .map(|prog| format!("{}: {prog}", self.tr("Programa não encontrado", "Program not found")))
                                .unwrap_or_else(|| err.message.clone()),
                        )
                    } else {
                        (self.tr("Erro ao iniciar sessão", "Failed to start session").to_string(), err.message.clone())
                    };
                    body = body.child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .bg(p.bg_base)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(p.text_muted).child(t))
                            .child(div().text_xs().text_color(p.text_subtle).child(d)),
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
                            .justify_between()
                            .px_3p5()
                            .py_3()
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .text_sm()
                            .text_color(p.text_primary)
                            .child(self.tr("Nova sessão", "New session"))
                            .child(btn_ghost("close-new-sess", self.tr("Fechar", "Close"), false, p).on_click(cx.listener(|this, _, _, cx| {
                                this.modal = Modal::None;
                                cx.notify();
                            }))),
                    )
                    .child(body);

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::ConfirmCloseWorkspace(wid) => {
                let wid_ok = wid.clone();
                let card = div()
                    .w(px(400.))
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
                            .child(self.tr("Fechar workspace?", "Close workspace?")),
                    )
                    .child(
                        div()
                            .p_3p5()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(self.tr(
                                "Há um turno em andamento ou uma permissão pendente neste workspace.",
                                "There is an active turn or pending permission in this workspace.",
                            )),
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
                            .child(btn_ghost("cancel-close-ws", self.tr("Cancelar", "Cancel"), false, p).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.modal = Modal::None;
                                    cx.notify();
                                },
                            )))
                            .child(btn_ghost("confirm-close-ws", self.tr("Fechar", "Close"), true, p).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.confirm_close_workspace(wid_ok.clone(), cx);
                                },
                            ))),
                    );
                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::Settings => {
                let is_themes = self.settings_section == SettingsSection::Themes;
                let is_langs = self.settings_section == SettingsSection::Languages;
                let is_notify = self.settings_section == SettingsSection::Notifications;
                let is_comp = self.settings_section == SettingsSection::ComputerUse;
                let is_plugins = self.settings_section == SettingsSection::Plugins;
                let is_updates = self.settings_section == SettingsSection::Updates;
                let has_update = matches!(self.update_status, UpdateStatus::Available(_))
                    || self.cli_updates.iter().any(|c| c.update_available);
                let is_dark = self.prefs.theme == ThemeMode::Dark;
                let is_pt = self.prefs.lang == Lang::PtBr;

                // Largura fixa do menu lateral no modal ampliado.
                let nav = div()
                    .w(px(180.))
                    .flex_none()
                    .h_full()
                    .bg(p.bg_base)
                    .border_r_1()
                    .border_color(p.border_subtle)
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().px_2().py_1().text_xs().text_color(p.text_subtle).child(self.tr("Configurações", "Settings")))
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
                    )
                    .child(
                        div()
                            .id("nav-notify")
                            .flex()
                            .items_center()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(is_notify, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .when(!is_notify, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_section = SettingsSection::Notifications;
                                cx.notify();
                            }))
                            .child(self.tr("Notificações", "Notifications")),
                    )
                    .child(
                        div()
                            .id("nav-computer-use")
                            .flex()
                            .items_center()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(is_comp, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .when(!is_comp, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_section = SettingsSection::ComputerUse;
                                cx.notify();
                            }))
                            .child("Computer Use"),
                    )
                    .child(
                        div()
                            .id("nav-plugins")
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(is_plugins, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .when(!is_plugins, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_section = SettingsSection::Plugins;
                                let _ = this.cmd.send(BridgeCmd::ListPlugins);
                                let _ = this.cmd.send(BridgeCmd::LoadPluginLogs { id: None });
                                cx.notify();
                            }))
                            .child("Plugins"),
                    )
                    .child(
                        div()
                            .id("nav-updates")
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(is_updates, |d| d.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .when(!is_updates, |d| d.text_color(p.text_muted).hover(move |s| s.bg(p.bg_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_section = SettingsSection::Updates;
                                cx.notify();
                            }))
                            .child(self.tr("Atualizações", "Updates"))
                            .when(has_update, |d| d.child(div().size(px(7.)).rounded_full().bg(p.status_idle))),
                    );

                let section_title = if is_themes {
                    self.tr("Temas", "Themes")
                } else if is_langs {
                    self.tr("Idiomas", "Languages")
                } else if is_notify {
                    self.tr("Notificações", "Notifications")
                } else if is_comp {
                    "Computer Use"
                } else if is_plugins {
                    "Plugins"
                } else {
                    self.tr("Atualizações", "Updates")
                };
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
                                .child(self.tr("Escolha a aparência do Luna Code.", "Choose the appearance of Luna Code.")),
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
                                                .border_color(rgba(0x0F172A24))
                                                .p_1p5()
                                                .flex()
                                                .gap_1()
                                                .child(div().w(px(12.)).h_full().rounded(px(3.)).bg(rgb(0xFFFFFF)))
                                                .child(div().flex_1().h(px(4.)).mt_2().rounded(px(2.)).bg(rgb(0x0F172A))),
                                        )
                                        .child(div().text_xs().text_color(p.text_primary).child("Light"))
                                        .child(div().text_xs().text_color(p.text_subtle).child(self.tr("Cinza gelo e ardósia", "Ice gray & slate"))),
                                ),
                        )
                } else if is_langs {
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(self.tr("Escolha o idioma da interface.", "Choose the interface language.")),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id("set-lang-pt")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(7.))
                                        .border_1()
                                        .cursor_pointer()
                                        .when(is_pt, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary))
                                        .when(!is_pt, |d| d.bg(p.bg_base).border_color(p.border_subtle))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs.lang = Lang::PtBr;
                                            this.prefs.save();
                                            cx.notify();
                                        }))
                                        .child(div().text_xs().text_color(p.text_primary).child("Português (Brasil)"))
                                        .child(div().text_xs().text_color(p.text_muted).child(if is_pt { "✓" } else { "" })),
                                )
                                .child(
                                    div()
                                        .id("set-lang-en")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(7.))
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
                                        .child(div().text_xs().text_color(p.text_muted).child(if !is_pt { "✓" } else { "" })),
                                ),
                        )
                } else if is_notify {
                    self.painel_notificacoes(p, cx)
                } else if is_comp {
                    self.painel_computer_use(p, cx)
                } else if is_plugins {
                    self.painel_plugins(p, cx)
                } else {
                    self.painel_atualizacoes(p, cx)
                };

                // Modal de configurações amplo e sempre com tamanho fixo independente da seção ou sessão.
                let card = div()
                    .w(px(720.))
                    .max_w(gpui::relative(0.92))
                    .h(px(540.))
                    .max_h(gpui::relative(0.9))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_hover)
                    .rounded(px(10.))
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
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_4()
                                    .py_3()
                                    .border_b_1()
                                    .border_color(p.border_subtle)
                                    .text_sm()
                                    .text_color(p.text_primary)
                                    .child(section_title)
                                    .child(btn_ghost("close-settings", self.tr("Fechar", "Close"), false, p).on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.modal = Modal::None;
                                            cx.notify();
                                        },
                                    ))),
                            )
                            .child(div().id("settings-body").flex_1().min_h_0().overflow_y_scroll().child(panel_body)),
                    );

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::Rename => {
                let card = div()
                    .w(px(400.))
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
                            .child(self.tr("Renomear sessão", "Rename session")),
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
                            .child(btn_ghost("cancel-rename", self.tr("Cancelar", "Cancel"), false, p).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.modal = Modal::None;
                                    cx.notify();
                                },
                            )))
                            .child(btn_primary("save-rename", self.tr("Salvar", "Save"), p).on_click(cx.listener(
                                |this, _, _, cx| {
                                    let text = this.rename_input.read(cx).text();
                                    this.commit_rename(text, cx);
                                },
                            ))),
                    );

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
            Modal::Search => {
                let query = self.search_input.read(cx).text();
                let st = self.state.borrow();
                let mut cache = self.search_cache.borrow_mut();
                let hits = cache.hits(&st, &query, self.prefs.lang);
                let mut list_box = div().flex().flex_col().gap_0p5().max_h(px(280.)).overflow_y_hidden().p_2();
                for (hi, hit) in hits.iter().enumerate() {
                    let sid = hit.session_id.clone();
                    let wid = hit.workspace_id.clone();
                    let cli_col = cli_brand_color(&hit.cli, p.text_primary);
                    list_box = list_box.child(
                        div()
                            .id(("search-hit", hi))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2p5()
                            .py_2()
                            .rounded(px(6.))
                            .text_xs()
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(move |st| st.bg(p.bg_surface_elevated).text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                {
                                    let mut st = this.state.borrow_mut();
                                    st.active_workspace_id = Some(wid.clone());
                                    if let Some(ws) = st.workspaces.iter_mut().find(|w| w.info.workspace_id == wid) {
                                        ws.info.active_session_id = Some(sid.clone());
                                    }
                                }
                                this.resume_workspace_sessions(&wid);
                                let _ = this.cmd.send(BridgeCmd::SelectWorkspace { workspace_id: wid.clone() });
                                let _ = this.cmd.send(BridgeCmd::SelectSessionTab {
                                    workspace_id: wid.clone(),
                                    session_id: sid.clone(),
                                });
                                this.modal = Modal::None;
                                this.sync_list_len(true);
                                this.sync_question_input(cx);
                                cx.notify();
                            }))
                            .child(cli_badge(&hit.cli, px(13.), cli_col, p))
                            .child(uma_linha(div().flex_1().min_w_0()).child(hit.label.clone())),
                    );
                }

                let card = div()
                    .w(px(520.))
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
                            .child(icon("icons/search.svg", px(14.), p.text_subtle))
                            .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                            .child(div().text_xs().text_color(p.text_subtle).child("Esc")),
                    )
                    .child(list_box);

                Some(div().absolute().inset_0().bg(p.modal_backdrop).flex().items_center().justify_center().child(card))
            }
        }
    }
}

fn is_dev_mode() -> bool {
    cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1")
}

fn main() {
    // AUMID e atalho do Menu Iniciar (P13): no Windows, em thread de fundo; fora dele não faz nada.
    notify::inicia_registro();
    visuals::install_skill_async();
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let cmd_tx = spawn_bridge(ui_tx);

    Application::new().with_assets(LunaAssets).run(move |cx: &mut App| {
        text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("ctrl-k", OpenSearch, Some("LunaApp")),
            KeyBinding::new("ctrl-b", ToggleSidebar, Some("LunaApp")),
            KeyBinding::new("ctrl-s", SaveFile, None),
            KeyBinding::new("ctrl-c", CopySelection, Some("LunaApp")),
            KeyBinding::new("escape", CloseModal, Some("LunaApp")),
        ]);

        // Sem isso o processo continua vivo (e o botao X "nao fecha") depois da ultima janela.
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Altura mínima não definida em `ui/design.md`: 0 mantém o comportamento anterior (sem mínimo).
                window_min_size: Some(size(px(tokens::WINDOW_MIN_WIDTH), px(0.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(if is_dev_mode() { "Luna Code [DEV]" } else { "Luna Code" }.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    // G2.24: ao voltar o foco para a janela, atualiza o painel Git (se aberto).
                    cx.observe_window_activation(window, |app: &mut LunaApp, window, cx| {
                        app.ao_mudar_ativacao_janela(window.is_window_active(), cx);
                    })
                    .detach();
                    LunaApp::new(cx, cmd_tx.clone(), ui_rx.clone())
                })
            },
        )
        .expect("falha ao abrir janela principal");
    });
}
