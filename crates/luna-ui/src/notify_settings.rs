//! Configurações > Notificações (P13): duas chaves, o grupo "Evento do teste" e o botão Testar.
//! O menu lateral fica em `main.rs`. A pré-visualização do aviso do mockup não é implementada (P13).

use crate::{btn_ghost, notify, tokens::Palette, LunaApp};
use gpui::{div, prelude::*, px, Context, Div, Stateful};

impl LunaApp {
    /// Corpo da seção Notificações (painel direito das Configurações).
    pub(crate) fn painel_notificacoes(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.lang;
        let chave_toast = linha_chave(
            "notify-toast",
            self.tr("Toast do Windows", "Windows toast"),
            self.tr("Avisa também com a janela em foco.", "Also notifies when the window is focused."),
            self.prefs.notify_toast,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.prefs.notify_toast = !this.prefs.notify_toast;
            this.prefs.save();
            this.teste_resultado = None;
            cx.notify();
        }));
        let chave_som = linha_chave(
            "notify-som",
            self.tr("Som da Luna", "Luna sound"),
            self.tr("Toca um som curto junto do aviso.", "Plays a short sound with the notification."),
            self.prefs.notify_sound,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.prefs.notify_sound = !this.prefs.notify_sound;
            this.prefs.save();
            this.teste_resultado = None;
            cx.notify();
        }));

        let opcoes = notify::EVENTOS.iter().enumerate().map(|(i, &ev)| {
            let sel = self.teste_evento == ev;
            div()
                .id(("notify-evento", i))
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_1()
                .rounded(px(7.))
                .border_1()
                .cursor_pointer()
                .when(sel, |d| d.bg(p.bg_surface_elevated).border_color(p.text_primary))
                .when(!sel, |d| d.bg(p.bg_base).border_color(p.border_subtle))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.teste_evento = ev;
                    this.teste_resultado = None;
                    cx.notify();
                }))
                .child(div().text_xs().text_color(p.text_primary).child(notify::titulo(ev, lang)))
                .child(div().text_xs().text_color(p.text_muted).child(if sel { "✓" } else { "" }))
        });
        let grupo = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(p.text_muted).child(self.tr("Evento do teste", "Test event")))
            .children(opcoes);

        let teste = div()
            .flex()
            .items_center()
            .gap_3()
            .child(btn_ghost("notify-testar", self.tr("Testar", "Test"), false, p).on_click(cx.listener(|this, _, _, cx| {
                this.testa_notificacao();
                cx.notify();
            })))
            .when_some(self.teste_resultado, |d, texto| d.child(div().text_xs().text_color(p.text_muted).child(texto)));

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(chave_toast)
            .child(chave_som)
            .child(grupo)
            .child(teste)
    }

    pub(crate) fn painel_computer_use(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let ligada = self.prefs.computer_use;
        let chave = linha_chave(
            "set-computer-use",
            self.tr("Ativar Computer Use", "Enable Computer Use"),
            self.tr(
                "Desligado por padrão: só executa quando você chamar /luna-computer. Quando ligado, os agentes podem controlar janelas, mouse, teclado e screenshots livremente.",
                "Off by default: only runs when you invoke /luna-computer. When on, agents can freely control windows, mouse, keyboard, and screenshots.",
            ),
            ligada,
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.prefs.computer_use = !this.prefs.computer_use;
            this.prefs.save();
            sync_computer_use_skill(this.prefs.computer_use);
            cx.notify();
        }));

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(chave)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(7.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_subtle)
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(if ligada {
                        self.tr(
                            "Estado: liberado automaticamente para os agentes (CLI `luna computer` e skill `/luna-computer`).",
                            "Status: enabled automatically for agents (`luna computer` CLI and `/luna-computer` skill).",
                        )
                    } else {
                        self.tr(
                            "Estado: desligado — só será usado quando você digitar `/luna-computer` no chat.",
                            "Status: disabled — only used when you type `/luna-computer` in chat.",
                        )
                    }),
            )
    }

    pub(crate) fn painel_atualizacoes(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let cur = crate::updater::current_version();
        let busy = matches!(
            self.update_status,
            crate::updater::UpdateStatus::Checking | crate::updater::UpdateStatus::Downloading { .. }
        );

        let (status_title, status_detail, notes_opt, available) = match &self.update_status {
            crate::updater::UpdateStatus::Idle => (
                self.tr("Pronto para verificar", "Ready to check").to_string(),
                format!("{} v{cur}", self.tr("Versão instalada:", "Installed version:")),
                None,
                false,
            ),
            crate::updater::UpdateStatus::Checking => (
                self.tr("Verificando atualizações...", "Checking for updates...").to_string(),
                format!("{} v{cur}", self.tr("Versão instalada:", "Installed version:")),
                None,
                false,
            ),
            crate::updater::UpdateStatus::UpToDate { latest } => (
                self.tr("Você está na versão mais recente", "You are up to date").to_string(),
                format!("{} v{cur} ({}: v{latest})", self.tr("Versão instalada:", "Installed version:"), self.tr("última", "latest")),
                None,
                false,
            ),
            crate::updater::UpdateStatus::Available(info) => (
                format!("{} v{}", self.tr("Nova versão disponível:", "New version available:"), info.version),
                format!("{} v{cur} -> v{}", self.tr("Atualização:", "Update:"), info.version),
                (!info.notes.is_empty()).then(|| info.notes.clone()),
                true,
            ),
            crate::updater::UpdateStatus::Downloading { version } => (
                format!("{} v{version}...", self.tr("Baixando atualização", "Downloading update")),
                self.tr("O instalador será iniciado automaticamente após o download.", "The installer will launch automatically after downloading.").to_string(),
                None,
                false,
            ),
            crate::updater::UpdateStatus::Error(err) => (
                self.tr("Falha ao verificar atualizações", "Update check failed").to_string(),
                err.clone(),
                None,
                false,
            ),
        };

        let mut actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                btn_ghost(
                    "btn-check-updates",
                    if busy {
                        self.tr("Verificando...", "Checking...")
                    } else {
                        self.tr("Verificar atualizações", "Check for updates")
                    },
                    false,
                    p,
                )
                .when(!busy, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.check_for_updates(cx);
                    }))
                }),
            );

        if available {
            actions = actions.child(
                crate::btn_primary("btn-install-update", self.tr("Atualizar Luna", "Update Luna"), p).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.install_available_update(cx);
                    },
                )),
            );
        }

        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().text_color(p.text_primary).child(status_title))
                    .child(div().text_xs().text_color(p.text_muted).child(status_detail)),
            )
            .child(actions);

        if let Some(notes) = notes_opt {
            body = body.child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_subtle)
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(notes),
            );
        }

        let mut cli_list = div()
            .mt_1()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(self.tr("CLIs dos Agentes", "Agent CLIs")),
                    )
                    .child(
                        btn_ghost(
                            "btn-check-clis",
                            if self.cli_checking {
                                self.tr("Verificando...", "Checking...")
                            } else {
                                self.tr("Verificar CLIs", "Check CLIs")
                            },
                            false,
                            p,
                        )
                        .when(!self.cli_checking, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.check_cli_updates(cx);
                            }))
                        }),
                    ),
            );

        for info in &self.cli_updates {
            let cli_key = info.cli;
            let ver_text = match (&info.installed_version, &info.latest_version) {
                (Some(cur), Some(lat)) if info.update_available => {
                    format!("v{cur} -> v{lat} {}", self.tr("disponível", "available"))
                }
                (Some(cur), _) => format!("v{cur}"),
                (None, _) => self.tr("Não encontrada", "Not found").to_string(),
            };
            let sub = info.message.clone().unwrap_or(ver_text);

            let mut row = div()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(p.bg_base)
                .border_1()
                .border_color(if info.update_available { p.perm_border } else { p.border_subtle })
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(div().text_xs().text_color(p.text_primary).child(info.name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(if info.update_available { p.status_idle } else { p.text_muted })
                                .child(sub),
                        ),
                );

            if info.update_available {
                let btn_id = match cli_key {
                    "claude" => "btn-upd-claude",
                    "codex" => "btn-upd-codex",
                    "opencode" => "btn-upd-opencode",
                    _ => "btn-upd-agy",
                };
                row = row.child(
                    crate::btn_primary(
                        btn_id,
                        if info.updating {
                            self.tr("Atualizando...", "Updating...")
                        } else {
                            self.tr("Atualizar", "Update")
                        },
                        p,
                    )
                    .when(!info.updating, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.update_single_cli(cli_key, cx);
                        }))
                    }),
                );
            }
            cli_list = cli_list.child(row);
        }

        body.child(cli_list)
    }
}

fn sync_computer_use_skill(enabled: bool) {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join(if cfg!(windows) { "luna.exe" } else { "luna" })))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(if cfg!(windows) { "luna.exe" } else { "luna" }));
    let mut cmd = std::process::Command::new(exe);
    cmd.args([
        "computer",
        "install-skill",
        if enabled { "--enabled" } else { "--disabled" },
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd.spawn();
}

/// Linha com título, descrição e chave à direita. Clicar em qualquer parte alterna a chave.
pub(crate) fn linha_chave(id: &'static str, titulo: &str, descricao: &str, ligada: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .cursor_pointer()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().text_xs().text_color(p.text_primary).child(titulo.to_string()))
                .child(div().text_xs().text_color(p.text_subtle).child(descricao.to_string())),
        )
        .child(chave_visual(ligada, p))
}

/// Chave 36 × 20 px com bolinha de 14 px (tokens.md §4.2). Ligada: trilho `text-primary`, bolinha à direita.
/// Desligada: trilho `bg-surface-elevated` com borda `border-hover`, bolinha `text-subtle` à esquerda.
fn chave_visual(ligada: bool, p: Palette) -> Div {
    let trilho = div()
        .flex()
        .items_center()
        .flex_none()
        .w(px(36.))
        .h(px(20.))
        .rounded_full()
        .border_1()
        .px(px(2.));
    let bolinha = div().size(px(14.)).rounded_full();
    if ligada {
        trilho
            .justify_end()
            .bg(p.text_primary)
            .border_color(p.text_primary)
            .child(bolinha.bg(p.text_primary_fg))
    } else {
        trilho
            .justify_start()
            .bg(p.bg_surface_elevated)
            .border_color(p.border_hover)
            .child(bolinha.bg(p.text_subtle))
    }
}
