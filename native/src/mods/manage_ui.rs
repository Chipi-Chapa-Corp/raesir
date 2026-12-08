use super::*;
use crate::views::{dialog_actions, modal, switch_pill, text_button};
use raesir_backend::mods::{ConflictReport, DetectedExtender, OverwriteSummary, PluginEntry};

#[derive(Clone, Debug)]
pub(super) struct DraggedMod {
    pub id: String,
    pub title: String,
}

pub(super) struct DragPreview(pub String);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        pill()
            .px(rems(0.9))
            .py(rems(0.45))
            .text_size(rems(0.95))
            .shadow_lg()
            .child(self.0.clone())
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}

fn open_directory(path: &std::path::Path) {
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(path);
        c
    };
    let _ = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

impl ModBrowser {
    pub(crate) fn refresh_mod_management(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let game = self.game.clone();
        let is_bethesda = raesir_backend::mods::is_bethesda_game(&game);
        cx.spawn(async move |this, cx| {
            let (modde, overwrite, conflicts, extender, plugins): (
                Option<Profile>,
                OverwriteSummary,
                ConflictReport,
                Option<(DetectedExtender, bool)>,
                Vec<PluginEntry>,
            ) = cx
                .background_executor()
                .spawn(async move {
                    let modde = backend.modde_profile(&game).ok().flatten();
                    let overwrite = backend.overwrite_summary(&game);
                    let conflicts = backend.mod_conflicts(&game);
                    let extender = backend.detected_script_extender(&game);
                    let plugins = if is_bethesda {
                        backend.bethesda_plugins(&game)
                    } else {
                        Vec::new()
                    };
                    (modde, overwrite, conflicts, extender, plugins)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(profile) = modde {
                    this.modde_profile = Some(profile);
                }
                this.overwrite = overwrite;
                if this.overwrite.is_empty() {
                    this.overwrite_open = false;
                }
                this.conflicts = conflicts;
                this.script_extender = extender;
                this.plugins = plugins;
                this.rebuild_rows(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn overwrite_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.overwrite.total_entries();
        let bounds = self.overwrite_bounds.clone();
        pill()
            .id("mods-overwrite-pill")
            .h(rems(2.9))
            .px(rems(0.75))
            .gap(rems(0.35))
            .cursor_pointer()
            .on_prepaint(move |paint, _, _| bounds.set(paint.bounds))
            .hover(|s| s.bg(rgba(0x303030cc)))
            .text_size(rems(0.95))
            .text_color(rgb(0xffd89b))
            .child(format!("Overwrite ({count})"))
            .child(icon("expand").size(rems(1.)))
            .tooltip(|_, cx| {
                cx.new(|_| {
                    crate::header::Tooltip(
                        "Files written by the game into the virtual overwrite layer".into(),
                    )
                })
                .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.overwrite_open = !this.overwrite_open;
                this.profiles_open = false;
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn overwrite_menu(
        &self,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut summary_parts = Vec::new();
        if self.overwrite.files > 0 {
            summary_parts.push(format!(
                "{} {} ({})",
                self.overwrite.files,
                if self.overwrite.files == 1 {
                    "file"
                } else {
                    "files"
                },
                format_bytes(self.overwrite.bytes)
            ));
        }
        if self.overwrite.deleted > 0 {
            summary_parts.push(format!("{} deleted", self.overwrite.deleted));
        }
        let summary_text = summary_parts.join(" · ");
        let has_files = self.overwrite.files > 0;
        let can_promote = has_files && self.can_install_modde();
        pill()
            .id("mods-overwrite-menu")
            .absolute()
            .top(bounds.bottom() + px(8.))
            .left(bounds.left())
            .w(rems(16.))
            .p(rems(0.5))
            .rounded(rems(1.))
            .flex_col()
            .items_stretch()
            .gap(rems(0.15))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if !this.overwrite_bounds.get().contains(&event.position) {
                    this.overwrite_open = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .px(rems(0.75))
                    .py(rems(0.35))
                    .text_size(rems(0.85))
                    .text_color(rgb(0xaabdb4))
                    .child(summary_text),
            )
            .child(
                text_button("overwrite-open-folder", "Open folder").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.overwrite_open = false;
                        if let Some(dir) = this.backend.overwrite_dir(&this.game) {
                            let _ = std::fs::create_dir_all(&dir);
                            open_directory(&dir);
                        }
                        cx.notify();
                    },
                )),
            )
            .when(can_promote, |d| {
                d.child(text_button("overwrite-into-mod", "Turn into mod").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.overwrite_open = false;
                        this.promote_overwrite(cx);
                    }),
                ))
            })
            .child(
                text_button("overwrite-clear", "Clear")
                    .text_color(rgb(0xffb4a2))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overwrite_open = false;
                        this.clear_overwrite_layer(cx);
                    })),
            )
            .into_any_element()
    }

    fn promote_overwrite(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.installing.is_some() {
            return;
        }
        self.loading = true;
        self.error = None;
        let backend = self.backend.clone();
        let game = self.game.clone();
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.promote_overwrite_to_mod(&game, "Overwrite") })
                .await;
            if let Ok((_, report)) = &result {
                owner
                    .update(cx, |owner, cx| owner.apply_report(report.clone(), cx))
                    .ok();
            }
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok((profile, _)) => {
                        this.apply_modde_profile(profile, cx);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn clear_overwrite_layer(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.installing.is_some() {
            return;
        }
        self.error = None;
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.clear_overwrite(&game) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.overwrite = OverwriteSummary::default();
                        this.overwrite_open = false;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn script_extender_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (extender, enabled) = self.script_extender.as_ref()?;
        let enabled = *enabled;
        let label = format!("{} launcher", extender.name);
        Some(
            pill()
                .id("mods-script-extender-toggle")
                .h(rems(2.5))
                .px(rems(0.8))
                .gap(rems(0.6))
                .cursor_pointer()
                .text_size(rems(0.95))
                .child(label)
                .child(switch_pill(enabled))
                .tooltip(|_, cx| {
                    cx.new(|_| {
                        crate::header::Tooltip(
                            "Switch between launching via the script extender and the default executable"
                                .into(),
                        )
                    })
                    .into()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = !enabled;
                    if let Some((_, ref mut state)) = this.script_extender {
                        *state = next;
                    }
                    let backend = this.backend.clone();
                    let game = this.game.clone();
                    cx.spawn(async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async move { backend.set_use_script_extender(&game, next) })
                            .await;
                        if let Err(error) = result {
                            this.update(cx, |this, cx| {
                                this.error = Some(error);
                                cx.notify();
                            })
                            .ok();
                        }
                    })
                    .detach();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(super) fn move_installed_mod(&mut self, id: String, delta: isize, cx: &mut Context<Self>) {
        if self.loading || self.installing.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.move_mod(&game, &id, delta) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(Some(profile)) => {
                        this.apply_modde_profile(profile, cx);
                    }
                    Ok(None) => {}
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn reorder_installed_mod(
        &mut self,
        id: String,
        target_index: usize,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.installing.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.reorder_mod(&game, &id, target_index) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(Some(profile)) => {
                        this.apply_modde_profile(profile, cx);
                    }
                    Ok(None) => {}
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn toggle_installed_mod(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.loading || self.installing.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_mod_enabled(&game, &id, enabled) })
                .await;
            if let Ok((_, report)) = &result {
                owner
                    .update(cx, |owner, cx| owner.apply_report(report.clone(), cx))
                    .ok();
            }
            this.update(cx, |this, cx| {
                match result {
                    Ok((Some(profile), _)) => {
                        this.apply_modde_profile(profile, cx);
                    }
                    Ok((None, _)) => {}
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn conflict_pill(
        &self,
        mod_id: &str,
        mod_name: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let info = self.conflicts.per_mod.get(mod_id)?;
        if !info.has_conflicts() {
            return None;
        }
        let label = match (info.winning_files, info.losing_files) {
            (w, 0) => format!("Overrides {w}"),
            (0, _) => "Overridden".to_owned(),
            (w, _) => format!("Overrides {w} · Overridden"),
        };
        let overridden = info.losing_files > 0;
        let id_owned = mod_id.to_owned();
        let name_owned = mod_name.to_owned();
        Some(
            div()
                .id(format!("mod-conflict-{mod_id}"))
                .px(rems(0.55))
                .py(rems(0.2))
                .rounded_full()
                .cursor_pointer()
                .text_size(rems(0.8))
                .font_weight(FontWeight::MEDIUM)
                .bg(if overridden {
                    rgba(0x4a3310d9)
                } else {
                    rgba(0x163829d9)
                })
                .text_color(if overridden {
                    rgb(0xffd280)
                } else {
                    rgb(0x9ff4bc)
                })
                .hover(|s| s.opacity(0.9))
                .child(label)
                .tooltip(|_, cx| {
                    cx.new(|_| crate::header::Tooltip("Inspect conflicting files".into()))
                        .into()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.dialog = Some(profile_ui::Dialog::Conflicts {
                        mod_id: id_owned.clone(),
                        mod_name: name_owned.clone(),
                    });
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(super) fn conflicts_dialog(
        &self,
        mod_id: &str,
        mod_name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let conflicts = self.conflicts.per_mod.get(mod_id).cloned().unwrap_or_default();
        let subtitle = if conflicts.fully_overridden {
            "Every file in this mod is currently overridden by a later mod in load order.".to_owned()
        } else {
            let mut parts = Vec::new();
            if conflicts.winning_files > 0 {
                parts.push(format!("Wins {} files", conflicts.winning_files));
            }
            if conflicts.losing_files > 0 {
                parts.push(format!("Overridden on {} files", conflicts.losing_files));
            }
            parts.join(" · ")
        };
        modal(38., |panel| {
            panel
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.25))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal()
                                .child(format!("Conflicts · {mod_name}")),
                        )
                        .when(!subtitle.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(rems(0.9))
                                    .text_color(rgb(0xaabdb4))
                                    .whitespace_normal()
                                    .child(subtitle),
                            )
                        }),
                )
                .child(
                    div()
                        .id("mod-conflicts-list")
                        .max_h(rems(22.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .children(conflicts.files.iter().map(|file| {
                            let losers = file
                                .losers
                                .iter()
                                .map(|(_, name)| name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            div()
                                .p(rems(0.55))
                                .rounded(rems(0.6))
                                .bg(rgba(0xffffff0d))
                                .flex()
                                .flex_col()
                                .gap(rems(0.2))
                                .child(
                                    div()
                                        .text_size(rems(0.9))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_normal()
                                        .child(file.path.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(rems(0.6))
                                        .text_size(rems(0.82))
                                        .child(
                                            div()
                                                .text_color(rgb(0x9ff4bc))
                                                .child(format!("Winner: {}", file.winner_name)),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(0xd8c39b))
                                                .child(format!("Overridden: {losers}")),
                                        ),
                                )
                        })),
                )
                .child(dialog_actions().child(
                    text_button("close-conflicts-dialog", "Close").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.dialog = None;
                            this.restore_focus(window, cx);
                            cx.notify();
                        },
                    )),
                ))
        })
        .into_any_element()
    }

    pub(super) fn plugins_view(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.plugins.is_empty() {
            return crate::views::empty_state(
                "No plugins installed",
                Some("Install a Bethesda mod containing .esp, .esm, or .esl plugins."),
                None,
            )
            .flex_1()
            .into_any_element();
        }
        let query = self.query.as_str();
        let total = self.plugins.len();
        let rows: Vec<(usize, PluginEntry)> = self
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                query.is_empty()
                    || p.name.to_lowercase().contains(query)
                    || p.mod_name.to_lowercase().contains(query)
            })
            .map(|(idx, p)| (idx, p.clone()))
            .collect();
        div()
            .id("bethesda-plugins-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(rems(1.5))
            .pb(rems(1.5))
            .flex()
            .flex_col()
            .gap(rems(0.45))
            .children(rows.into_iter().map(|(idx, entry)| {
                let name_up = entry.name.clone();
                let name_down = entry.name.clone();
                let name_toggle = entry.name.clone();
                let enabled = entry.enabled;
                let can_up = idx > 0;
                let can_down = idx + 1 < total;
                pill()
                    .w_full()
                    .rounded(rems(0.9))
                    .px(rems(0.9))
                    .py(rems(0.55))
                    .justify_between()
                    .gap(rems(0.8))
                    .when(!enabled, |d| d.opacity(0.6))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.65))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .w(rems(2.2))
                                    .flex_none()
                                    .text_size(rems(0.85))
                                    .text_color(rgb(0x8ea399))
                                    .child(format!("#{}", idx + 1)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.1))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.45))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(entry.name.clone()),
                                            )
                                            .when(entry.master, |d| {
                                                d.child(
                                                    div()
                                                        .px(rems(0.4))
                                                        .py(rems(0.08))
                                                        .rounded_full()
                                                        .bg(rgba(0xffffff1a))
                                                        .text_size(rems(0.75))
                                                        .text_color(rgb(0xc6ded2))
                                                        .child("Master"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(0.85))
                                            .text_color(rgb(0x9db2a7))
                                            .child(entry.mod_name.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.35))
                            .flex_none()
                            .child(
                                button(("plugin-up", idx), "collapse", false)
                                    .opacity(if can_up { 1. } else { 0.35 })
                                    .when(can_up, |d| {
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            this.move_plugin(name_up.clone(), -1, cx);
                                        }))
                                    }),
                            )
                            .child(
                                button(("plugin-down", idx), "expand", false)
                                    .opacity(if can_down { 1. } else { 0.35 })
                                    .when(can_down, |d| {
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            this.move_plugin(name_down.clone(), 1, cx);
                                        }))
                                    }),
                            )
                            .child(
                                div()
                                    .id(("plugin-toggle", idx))
                                    .cursor_pointer()
                                    .child(switch_pill(enabled))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_plugin(name_toggle.clone(), !enabled, cx);
                                    })),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn toggle_plugin(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_bethesda_plugin_enabled(&game, &name, enabled) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(plugins) => this.plugins = plugins,
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn move_plugin(&mut self, name: String, delta: isize, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.move_bethesda_plugin(&game, &name, delta) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(plugins) => this.plugins = plugins,
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
