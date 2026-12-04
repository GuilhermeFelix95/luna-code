//! Configurações > Plugins: instalar (pasta local ou GitHub), ativar/desativar e remover.

use crate::{bridge::BridgeCmd, tokens::Palette, LunaApp};
use gpui::{div, prelude::*, px, AsyncApp, Context, Div, ElementId, PathPromptOptions, SharedString, Stateful, WeakEntity};

fn btn_plugin(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded(px(6.))
        .border_1()
        .text_xs()
        .cursor_pointer()
        .when(active, |d| d.bg(p.bg_surface_elevated).border_color(p.border_hover).text_color(p.text_primary))
        .when(!active, |d| {
            d.bg(p.bg_surface)
                .border_color(p.border_subtle)
                .text_color(p.text_muted)
                .hover(move |s| s.bg(p.bg_surface_elevated).text_color(p.text_primary))
        })
        .child(label.into())
}

impl LunaApp {
    /// Corpo da seção Plugins (painel direito das Configurações).
    pub(crate) fn painel_plugins(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let install_bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(6.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(self.plugin_source_input.clone()),
            )
            .child(
                btn_plugin("plugin-install-btn", self.tr("Instalar", "Install"), true, p).on_click(
                    cx.listener(|this, _, _, cx| {
                        let source = this.plugin_source_input.read(cx).text().trim().to_string();
                        if source.is_empty() {
                            this.plugin_status = Some((
                                false,
                                this.tr(
                                    "Informe `owner/repo`, URL git ou caminho local.",
                                    "Enter `owner/repo`, git URL, or local path.",
                                )
                                .to_string(),
                            ));
                            cx.notify();
                            return;
                        }
                        this.plugin_busy = true;
                        this.plugin_status = Some((
                            true,
                            this.tr("Instalando plugin...", "Installing plugin...").to_string(),
                        ));
                        let _ = this.cmd.send(BridgeCmd::InstallPlugin { source });
                        cx.notify();
                    }),
                ),
            )
            .child(
                btn_plugin("plugin-pick-dir", self.tr("Pasta...", "Folder..."), false, p).on_click(
                    cx.listener(|this, _, _, cx| {
                        let rx = cx.prompt_for_paths(PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some(
                                this.tr("Selecionar pasta do plugin", "Select plugin folder").into(),
                            ),
                        });
                        cx.spawn(async move |this: WeakEntity<LunaApp>, cx: &mut AsyncApp| {
                            let picked = match rx.await {
                                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                                _ => None,
                            };
                            if let Some(dir) = picked {
                                let _ = this.update(cx, |app, cx| {
                                    let path = dir.display().to_string();
                                    app.plugin_busy = true;
                                    app.plugin_status = Some((
                                        true,
                                        app.tr("Instalando plugin local...", "Installing local plugin...")
                                            .to_string(),
                                    ));
                                    let _ = app.cmd.send(BridgeCmd::InstallPlugin { source: path });
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    }),
                ),
            )
            .child(
                btn_plugin("plugin-reload-btn", self.tr("Recarregar", "Reload"), false, p).on_click(
                    cx.listener(|this, _, _, cx| {
                        let _ = this.cmd.send(BridgeCmd::ReloadPlugins);
                        cx.notify();
                    }),
                ),
            );

        let mut list_col = div()
            .id("plugins-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();

        if self.plugins.is_empty() {
            list_col = list_col.child(
                div()
                    .p_3()
                    .rounded(px(7.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_subtle)
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(self.tr(
                        "Nenhum plugin instalado. Adicione uma pasta local com `luna-plugin.toml` ou informe `owner/repo` do GitHub.",
                        "No plugins installed. Add a local folder with `luna-plugin.toml` or enter a GitHub `owner/repo`.",
                    )),
            );
        } else {
            for (idx, plugin) in self.plugins.iter().enumerate() {
                let id_toggle = plugin.id.clone();
                let next_enabled = !plugin.enabled;
                let id_remove = plugin.id.clone();

                let toggle_label = if plugin.enabled {
                    self.tr("Desativar", "Disable")
                } else {
                    self.tr("Ativar", "Enable")
                };

                let status_text = if !plugin.compatible {
                    self.tr("Incompatível", "Incompatible")
                } else if plugin.enabled {
                    self.tr("Ativo", "Enabled")
                } else {
                    self.tr("Desativado", "Disabled")
                };

                let mut cap_parts = Vec::new();
                if !plugin.panes.is_empty() {
                    cap_parts.push(format!("{} pane(s)", plugin.panes.len()));
                }
                if !plugin.actions.is_empty() {
                    cap_parts.push(format!("{} ação(ões)", plugin.actions.len()));
                }
                if !plugin.commands.is_empty() {
                    cap_parts.push(
                        plugin
                            .commands
                            .iter()
                            .map(|c| format!("/{}", c.name.trim_start_matches('/')))
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                }

                let mut card = div()
                    .p_2p5()
                    .rounded(px(7.))
                    .bg(p.bg_base)
                    .border_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_primary)
                                            .child(format!("{} v{}", plugin.name, plugin.version)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child(format!("({}) · {}", plugin.id, status_text)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        btn_plugin(("plugin-toggle", idx), toggle_label, plugin.enabled, p)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.cmd.send(BridgeCmd::SetPluginEnabled {
                                                    id: id_toggle.clone(),
                                                    enabled: next_enabled,
                                                });
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        btn_plugin(
                                            ("plugin-remove", idx),
                                            self.tr("Remover", "Remove"),
                                            false,
                                            p,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.cmd.send(BridgeCmd::RemovePlugin {
                                                id: id_remove.clone(),
                                            });
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    );

                if !plugin.description.is_empty() {
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(plugin.description.clone()),
                    );
                }

                let meta = if cap_parts.is_empty() {
                    format!("{} · {}", plugin.source, plugin.path)
                } else {
                    format!("{} · {} · {}", plugin.source, cap_parts.join(" · "), plugin.path)
                };
                card = card.child(div().text_xs().text_color(p.text_muted).child(meta));

                list_col = list_col.child(card);
            }
        }

        let mut root = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(self.tr(
                        "Instale plugins via `owner/repo` do GitHub, URL git ou selecionando uma pasta local. Use o menu Plugins no topo ou `/` no chat para executá-los.",
                        "Install plugins via GitHub `owner/repo`, git URL, or a local folder. Use the top Plugins menu or `/` in chat to run them.",
                    )),
            )
            .child(install_bar);

        if let Some((ok, ref msg)) = self.plugin_status {
            root = root.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(if ok { p.text_muted } else { p.status_error })
                    .child(msg.clone()),
            );
        }

        root.child(list_col)
    }
}
