use crate::{
    Launcher,
    icons::icon,
    views::{modal, switch_pill, text_button, wrap_warning_paths},
};
use gpui::{prelude::*, *};
use raesir_backend::{
    launch_tuning::{
        GlobalLaunchDefaults,
        gamemode::GameModeInstallState,
        gpu::GpuVendor,
    },
    model::Os,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    #[default]
    General,
    Performance,
    Overlay,
    Library,
    Sync,
}

impl SettingsSection {
    pub(crate) fn list(is_linux: bool) -> Vec<Self> {
        if is_linux {
            vec![
                Self::General,
                Self::Performance,
                Self::Overlay,
                Self::Library,
                Self::Sync,
            ]
        } else {
            vec![Self::General, Self::Overlay, Self::Library, Self::Sync]
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Performance => "Performance",
            Self::Overlay => "Overlay",
            Self::Library => "Library",
            Self::Sync => "Sync & Data",
        }
    }

    pub(crate) fn icon_name(self) -> &'static str {
        match self {
            Self::General => "cogged-wheel-system-symbolic",
            Self::Performance => "rare",
            Self::Overlay => "eye",
            Self::Library => "library-symbolic",
            Self::Sync => "cloud",
        }
    }
}

fn row_shell(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .min_h(rems(2.85))
        .px(rems(0.65))
        .py(rems(0.45))
        .rounded(rems(0.75))
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(0.85))
        .hover(|s| s.bg(rgba(0xffffff0e)))
}

fn row_label(icon_name: &'static str, label: &'static str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(rems(0.7))
        .child(
            icon(icon_name)
                .size(rems(1.15))
                .text_color(rgb(0xc2d2ca)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_color(rgb(0xf0f8f3))
                .child(label),
        )
}

fn switch_row(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    row_shell(id)
        .cursor_pointer()
        .child(row_label(icon_name, label))
        .child(switch_pill(enabled))
}

fn action_pill(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
    text_button(id, label)
        .min_h(rems(2.25))
        .px(rems(0.85))
        .py(rems(0.35))
        .rounded_full()
        .bg(rgba(0xffffff14))
        .text_color(rgb(0xf0f8f3))
        .hover(|s| s.bg(rgba(0xffffff24)))
}

fn divider() -> Div {
    div()
        .w_full()
        .h(px(1.))
        .my(rems(0.4))
        .bg(rgba(0xffffff14))
}

impl Launcher {
    pub(crate) fn maybe_auto_install_gamemode(&mut self, cx: &mut Context<Self>) {
        if self.host != Os::Linux || self.gamemode_busy {
            return;
        }
        let defaults = self.backend.launch_defaults();
        if !defaults.gamemode || defaults.gamemode_auto_install_dismissed {
            return;
        }
        if self.backend.gamemode_state().available() {
            return;
        }
        self.gamemode_busy = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.install_gamemode() })
                .await;
            this.update(cx, |this, cx| {
                this.gamemode_busy = false;
                if result.is_ok() {
                    this.notice("GameMode installed.".into(), cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn update_launch_defaults(
        &mut self,
        mutate: impl FnOnce(&mut GlobalLaunchDefaults),
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = self.backend.update_launch_defaults(mutate) {
            self.notice(err, cx);
        }
        cx.notify();
    }

    fn install_gamemode_now(&mut self, cx: &mut Context<Self>) {
        if self.gamemode_busy {
            return;
        }
        self.gamemode_busy = true;
        let _ = self
            .backend
            .update_launch_defaults(|d| d.gamemode_auto_install_dismissed = false);
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.install_gamemode() })
                .await;
            this.update(cx, |this, cx| {
                this.gamemode_busy = false;
                match result {
                    Ok(()) => this.notice("GameMode installed.".into(), cx),
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn uninstall_gamemode_now(&mut self, cx: &mut Context<Self>) {
        if self.gamemode_busy {
            return;
        }
        self.gamemode_busy = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.uninstall_gamemode()?;
                    let _ = backend.update_launch_defaults(|d| {
                        d.gamemode = false;
                        d.gamemode_auto_install_dismissed = true;
                    });
                    Ok::<(), String>(())
                })
                .await;
            this.update(cx, |this, cx| {
                this.gamemode_busy = false;
                match result {
                    Ok(()) => this.notice("GameMode removed.".into(), cx),
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_linux = self.host == Os::Linux;
        let sections = SettingsSection::list(is_linux);
        let active = if !is_linux && self.settings_section == SettingsSection::Performance {
            SettingsSection::General
        } else {
            self.settings_section
        };
        let warnings = self
            .report
            .as_ref()
            .map(|r| r.warnings.clone())
            .unwrap_or_default();
        let console_active = self.console_mode;

        let sidebar = div()
            .w(rems(13.))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .gap(rems(0.75))
            .pr(rems(1.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .child(
                        div()
                            .px(rems(0.75))
                            .pb(rems(0.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(1.25))
                            .text_color(rgb(0xf0f8f3))
                            .child("Settings"),
                    )
                    .children(sections.into_iter().enumerate().map(|(idx, section)| {
                        let selected = section == active;
                        div()
                            .id(("settings-nav", idx))
                            .w_full()
                            .px(rems(0.75))
                            .py(rems(0.55))
                            .rounded(rems(0.8))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(rems(0.65))
                            .bg(if selected {
                                rgba(0xffffff1c)
                            } else {
                                rgba(0x00000000)
                            })
                            .text_color(if selected {
                                rgb(0xf0f8f3)
                            } else {
                                rgb(0xc4d0ca)
                            })
                            .hover(|s| {
                                s.bg(if selected {
                                    rgba(0xffffff22)
                                } else {
                                    rgba(0xffffff10)
                                })
                            })
                            .child(
                                icon(section.icon_name())
                                    .size(rems(1.15))
                                    .text_color(if selected {
                                        rgb(0xf0f8f3)
                                    } else {
                                        rgb(0xb4c2bc)
                                    }),
                            )
                            .child(div().child(section.label()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings_section = section;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .id("settings-console-mode-btn")
                    .w_full()
                    .px(rems(0.75))
                    .py(rems(0.55))
                    .rounded(rems(0.8))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(rems(0.65))
                    .bg(if console_active {
                        rgba(0x9ff4bc28)
                    } else {
                        rgba(0xffffff10)
                    })
                    .text_color(rgb(0xf0f8f3))
                    .hover(|s| s.bg(rgba(0xffffff1c)))
                    .child(icon("gamepad").size(rems(1.15)).text_color(rgb(0xdce6e1)))
                    .child(if console_active {
                        "Exit Console Mode"
                    } else {
                        "Console Mode"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.menu = false;
                        this.toggle_console_mode(window, cx);
                    })),
            );

        let body = match active {
            SettingsSection::General => self.settings_general_view(cx),
            SettingsSection::Performance => self.settings_performance_view(cx),
            SettingsSection::Overlay => self.settings_overlay_view(cx),
            SettingsSection::Library => self.settings_library_view(cx),
            SettingsSection::Sync => self.settings_sync_view(warnings, cx),
        };

        let content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(rems(0.85))
            .pl(rems(0.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(1.25))
                            .text_color(rgb(0xf0f8f3))
                            .child(active.label()),
                    )
                    .child(
                        crate::header::button("close-settings", "close", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.menu = false;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_scroll)
                    .flex()
                    .flex_col()
                    .gap(rems(0.15))
                    .child(body),
            );

        modal(46., |panel| {
            panel
                .h(rems(34.))
                .max_h(relative(0.84))
                .p(rems(1.5))
                .flex_row()
                .items_stretch()
                .gap(rems(0.5))
                .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.button == MouseButton::Left
                        && !this.settings_bounds.get().contains(&event.position)
                    {
                        this.menu = false;
                        cx.notify();
                    }
                }))
                .child(sidebar)
                .child(div().w(px(1.)).my(rems(0.25)).bg(rgba(0xffffff14)))
                .child(content)
        })
    }

    fn settings_general_view(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        let focus_row = |idx: usize, d: Stateful<Div>| {
            d.when(focused == Some(idx), |d| {
                d.bg(rgba(crate::console::glyphs::FOCUS_BG))
            })
        };
        div()
            .flex()
            .flex_col()
            .gap(rems(0.15))
            .child(
                focus_row(
                    0,
                    switch_row(
                        "automatic-game-updates-setting",
                        "sync",
                        "Automatic game updates",
                        self.backend.automatic_game_updates(),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_automatic_game_updates(!backend.automatic_game_updates());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    this.check_game_updates(false, cx);
                    cx.notify();
                })),
            )
            .child(
                focus_row(
                    1,
                    switch_row(
                        "exit-with-game-setting",
                        "stop",
                        "Exit with game",
                        self.backend.exit_with_game(),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_exit_with_game(!backend.exit_with_game());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                })),
            )
            .child(
                switch_row(
                    "close-to-tray-setting",
                    "minimize",
                    "Close to tray",
                    self.backend.close_to_tray(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_close_to_tray(cx);
                })),
            )
            .child(
                switch_row(
                    "start-with-system-setting",
                    "this",
                    "Start with system",
                    self.backend.start_with_system(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_start_with_system(cx);
                })),
            )
            .child(
                switch_row(
                    "mod-uri-handlers-setting",
                    "mods",
                    "Handle nxm:// & ror2mm:// links",
                    self.uri_handlers_registered,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_uri_handlers(cx);
                })),
            )
    }

    fn settings_performance_view(&self, cx: &mut Context<Self>) -> Div {
        let defaults = self.backend.launch_defaults();
        let gm_state = self.backend.gamemode_state();
        let gm_busy = self.gamemode_busy;
        let gpus = self.backend.detected_gpus();
        let show_anti_lag = gpus.is_empty()
            || gpus
                .iter()
                .any(|g| matches!(g.vendor, GpuVendor::Amd | GpuVendor::Intel));

        div()
            .flex()
            .flex_col()
            .gap(rems(0.15))
            .child(
                row_shell("global-gamemode-row")
                    .child(row_label("rare", "GameMode"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .when(gm_state == GameModeInstallState::NotInstalled, |d| {
                                d.child(
                                    action_pill(
                                        "install-gamemode-btn",
                                        if gm_busy { "Installing…" } else { "Install" },
                                    )
                                    .when(!gm_busy, |b| {
                                        b.on_click(cx.listener(|this, _, _, cx| {
                                            this.install_gamemode_now(cx);
                                        }))
                                    }),
                                )
                            })
                            .when(gm_state == GameModeInstallState::Managed, |d| {
                                d.child(
                                    action_pill(
                                        "uninstall-gamemode-btn",
                                        if gm_busy { "Removing…" } else { "Remove" },
                                    )
                                    .when(!gm_busy, |b| {
                                        b.on_click(cx.listener(|this, _, _, cx| {
                                            this.uninstall_gamemode_now(cx);
                                        }))
                                    }),
                                )
                            })
                            .child(
                                div()
                                    .id("global-gamemode-switch")
                                    .cursor_pointer()
                                    .child(switch_pill(defaults.gamemode))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_launch_defaults(
                                            |d| d.gamemode = !d.gamemode,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .when(show_anti_lag, |d| {
                d.child(
                    switch_row(
                        "global-antilag-setting",
                        "trending",
                        "Mesa Anti-Lag",
                        defaults.anti_lag,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_launch_defaults(|d| d.anti_lag = !d.anti_lag, cx);
                    })),
                )
            })
            .child(
                switch_row(
                    "global-wayland-setting",
                    "fullscreen",
                    "Native Wayland (Proton)",
                    defaults.wayland,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_launch_defaults(|d| d.wayland = !d.wayland, cx);
                })),
            )
            .child(
                switch_row(
                    "global-low-latency-setting",
                    "rare",
                    "Low-Latency Queue (DXVK)",
                    defaults.low_latency,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_launch_defaults(|d| d.low_latency = !d.low_latency, cx);
                })),
            )
            .child(divider())
            .child(
                row_shell("manage-proton-row")
                    .child(row_label("linux", "Proton"))
                    .child(action_pill("manage-proton-setting", "Manage").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_proton_manager(None, cx);
                        }),
                    )),
            )
            .child(
                row_shell("configure-mangohud-row")
                    .child(row_label("trending", "MangoHud"))
                    .child(action_pill("configure-mangohud-setting", "Configure").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_mangohud_settings(None, cx);
                        }),
                    )),
            )
    }

    fn settings_overlay_view(&self, cx: &mut Context<Self>) -> Div {
        let overlay_enabled = self.backend.overlay_config().enabled;
        div()
            .flex()
            .flex_col()
            .gap(rems(0.15))
            .child(
                row_shell("in-game-overlay-row")
                    .child(row_label("eye", "In-game overlay"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .when(overlay_enabled, |d| {
                                d.child(
                                    action_pill("configure-overlay-setting", "Configure").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.open_overlay_settings(cx);
                                        }),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .id("in-game-overlay-setting")
                                    .cursor_pointer()
                                    .child(switch_pill(overlay_enabled))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_overlay_config(|c| c.enabled = !c.enabled, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                row_shell("configure-replay-row")
                    .child(row_label("fullscreen", "Instant Replay"))
                    .child(action_pill("configure-replay-setting", "Configure").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_replay_settings(cx);
                        }),
                    )),
            )
    }

    fn settings_library_view(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        div()
            .flex()
            .flex_col()
            .gap(rems(0.15))
            .child(
                switch_row(
                    "always-show-drive-filter-setting",
                    "other",
                    "Always show drive filter",
                    self.backend.always_show_drive_filter(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_always_show_drive_filter(!backend.always_show_drive_filter());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    this.sync_drive_filter_visibility(cx);
                })),
            )
            .child(
                switch_row(
                    "always-show-linux-compatibility-setting",
                    "linux",
                    "Always show Linux compatibility",
                    self.backend.always_show_linux_compatibility(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_always_show_linux_compatibility(
                        !backend.always_show_linux_compatibility(),
                    );
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    this.sync_linux_compatibility_visibility(cx);
                })),
            )
            .child(
                switch_row(
                    "console-on-connect-setting",
                    "gamepad",
                    "Open Console Mode on controller connect",
                    self.backend.console_on_connect(),
                )
                .when(focused == Some(2), |d| {
                    d.bg(rgba(crate::console::glyphs::FOCUS_BG))
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_console_on_connect(!backend.console_on_connect());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                })),
            )
            .child(divider())
            .child(
                row_shell("configure-providers-row")
                    .when(focused == Some(3), |d| {
                        d.bg(rgba(crate::console::glyphs::FOCUS_BG))
                    })
                    .child(row_label("store", "Providers"))
                    .child(action_pill("configure-providers-setting", "Configure").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_providers(cx);
                        }),
                    )),
            )
            .child(
                row_shell("inspect-storage-row")
                    .child(row_label("other", "Storage"))
                    .child(action_pill("inspect-storage-setting", "Inspect").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_storage_modal(cx);
                        }),
                    )),
            )
            .child(
                row_shell("open-statistics-row")
                    .child(row_label("trending", "Statistics"))
                    .child(action_pill("open-statistics-setting", "Open").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_statistics(cx);
                        }),
                    )),
            )
    }

    fn settings_sync_view(&self, warnings: Vec<String>, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        div()
            .flex()
            .flex_col()
            .gap(rems(0.25))
            .child(
                row_shell("configure-sync-row")
                    .child(row_label("cloud", "Sync & Backups"))
                    .child(action_pill("configure-sync-setting", "Configure").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open_sync_modal(cx);
                        }),
                    )),
            )
            .when(raesir_backend::mods::nexus_account::configured(), |d| {
                d.child(divider()).child(
                    div()
                        .rounded(rems(0.75))
                        .px(rems(0.65))
                        .py(rems(0.35))
                        .when(focused == Some(4), |d| {
                            d.bg(rgba(crate::console::glyphs::FOCUS_BG))
                        })
                        .child(self.nexus_account_settings(cx)),
                )
            })
            .when(!warnings.is_empty(), |d| {
                d.child(divider()).child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(rems(0.65))
                        .py(rems(0.35))
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .children(warnings.into_iter().map(|warning| {
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_start()
                                .gap(rems(0.55))
                                .child(
                                    icon("warning")
                                        .size(rems(1.1))
                                        .text_color(rgb(0xd8c39b)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(rgb(0xd8c39b))
                                        .whitespace_normal()
                                        .child(wrap_warning_paths(&warning)),
                                )
                        })),
                )
            })
    }
}
