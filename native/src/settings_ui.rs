use crate::{
    Launcher,
    icons::icon,
    theme,
    views::{modal, wrap_warning_paths},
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
}

fn row_shell(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .min_h(rems(3.5))
        .px(rems(0.65))
        .py(rems(0.65))
        .rounded(rems(0.75))
        .border_2()
        .border_color(rgba(0x00000000))
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(1.1))
        .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
}

fn row_copy(label: &'static str, desc: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(rems(0.1))
        .child(
            div()
                .whitespace_normal()
                .font_weight(FontWeight::MEDIUM)
                .text_size(rems(1.15))
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(label),
        )
        .child(
            div()
                .whitespace_normal()
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .text_color(rgb(theme::TEXT_DIM))
                .child(desc.into()),
        )
}

fn switch_row(
    id: impl Into<ElementId>,
    label: &'static str,
    desc: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    row_shell(id)
        .cursor_pointer()
        .child(row_copy(label, desc))
        .child(theme::filament_switch(enabled, true))
}

fn format_shader_cache_size(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.0} MB", bytes as f64 / MIB)
    } else {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    }
}

fn action_link(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(rems(0.75))
        .py(rems(0.4))
        .rounded_full()
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(rems(0.35))
        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::ACCENT))
        .hover(|s| s.bg(rgba(theme::HOVER_WASH)).text_color(rgb(theme::ACCENT_HI)))
        .child(label)
        .child(
            icon("next")
                .size(rems(0.85))
                .text_color(rgb(theme::ACCENT)),
        )
}

fn divider() -> Div {
    div().w_full().py(rems(0.15)).child(theme::hairline())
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

    pub(crate) fn show_anti_lag_setting(&self) -> bool {
        let gpus = self.backend.detected_gpus();
        gpus.is_empty()
            || gpus
                .iter()
                .any(|g| matches!(g.vendor, GpuVendor::Amd | GpuVendor::Intel))
    }

    pub(crate) fn show_steam_shader_settings(&self) -> bool {
        self.host == Os::Linux && self.backend.has_local_steam()
    }

    pub(crate) fn refresh_steam_shader_settings(&mut self, cx: &mut Context<Self>) {
        if !self.show_steam_shader_settings() || self.steam_shaders_busy {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.steam_shader_settings() })
                .await;
            if let Ok(Some(settings)) = result {
                let _ = this.update(cx, |this, cx| {
                    if !this.steam_shaders_busy {
                        this.steam_shaders = Some(settings);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn toggle_steam_shader_enabled(&mut self, cx: &mut Context<Self>) {
        if !self.show_steam_shader_settings() || self.steam_shaders_busy {
            return;
        }
        let next = !self.steam_shaders.map_or(true, |s| s.enabled);
        self.steam_shaders_busy = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_steam_shader_enabled(next) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.steam_shaders_busy = false;
                match result {
                    Ok(settings) => this.steam_shaders = Some(settings),
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_steam_shader_background(&mut self, cx: &mut Context<Self>) {
        if !self.show_steam_shader_settings() || self.steam_shaders_busy {
            return;
        }
        if self.steam_shaders.is_some_and(|s| !s.enabled) {
            return;
        }
        let next = !self.steam_shaders.is_some_and(|s| s.background_processing);
        self.steam_shaders_busy = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_steam_shader_background_processing(next) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.steam_shaders_busy = false;
                match result {
                    Ok(settings) => this.steam_shaders = Some(settings),
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn update_launch_defaults(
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
            .w(rems(13.5))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .gap(rems(1.))
            .py(rems(0.35))
            .pr(rems(0.75))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.35))
                    .when(console_active, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.4))
                                .pl(rems(0.35))
                                .pb(rems(0.25))
                                .child(crate::console::glyphs::glyph_badge(
                                    self.gamepad_family,
                                    crate::gamepad::Pad::LB,
                                ))
                                .child(crate::console::glyphs::glyph_badge(
                                    self.gamepad_family,
                                    crate::gamepad::Pad::RB,
                                )),
                        )
                    })
                    .children(sections.into_iter().enumerate().map(|(idx, section)| {
                        let selected = section == active;
                        div()
                            .id(("settings-nav", idx))
                            .w_full()
                            .pl(rems(0.35))
                            .py(rems(0.25))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(rems(0.6))
                            .text_size(rems(1.4))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if selected {
                                rgb(theme::TEXT_HI)
                            } else {
                                rgb(theme::TEXT_DIM)
                            })
                            .hover(move |s| {
                                s.text_color(rgb(theme::TEXT_HI))
                            })
                            .child(if selected {
                                theme::accent_dot(0.36)
                            } else {
                                div().size(rems(0.36)).flex_none()
                            })
                            .child(div().child(section.label()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings_section = section;
                                if section == SettingsSection::Performance {
                                    this.refresh_steam_shader_settings(cx);
                                }
                                cx.notify();
                            }))
                    })),
            )
            .when(!console_active, |d| {
                d.child(
                    div()
                        .id("settings-console-mode-btn")
                        .w_full()
                        .px(rems(0.55))
                        .py(rems(0.55))
                        .rounded(rems(0.75))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(rems(0.6))
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .font_weight(FontWeight::MEDIUM)
                        .bg(rgba(0x00000000))
                        .text_color(rgb(theme::TEXT_MID))
                        .hover(|s| {
                            s.bg(rgba(theme::HOVER_WASH))
                                .text_color(rgb(theme::TEXT_HI))
                        })
                        .child(
                            icon("gamepad")
                                .size(rems(1.1))
                                .text_color(rgb(theme::TEXT_MID)),
                        )
                        .child("Enter Console Mode")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.menu = false;
                            this.toggle_console_mode(window, cx);
                        })),
                )
            });

        let body = match active {
            SettingsSection::General => self.settings_general_view(cx),
            SettingsSection::Performance => self.settings_performance_view(cx),
            SettingsSection::Overlay => self.settings_overlay_view(cx),
            SettingsSection::Library => self.settings_library_view(cx),
            SettingsSection::Sync => self.settings_sync_view(warnings, cx),
        };

        if console_active {
            let family = self.gamepad_family;
            let console_sections = SettingsSection::list(is_linux);
            let top_tabs = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.75))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.35))
                        .child(crate::console::glyphs::glyph_badge(
                            family,
                            crate::gamepad::Pad::LB,
                        ))
                        .children(console_sections.into_iter().enumerate().map(
                            |(idx, section)| {
                                let selected = section == active;
                                div()
                                    .id(("console-settings-tab", idx))
                                    .px(rems(0.85))
                                    .py(rems(0.35))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .font_weight(if selected {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .when(selected, |d| {
                                        d.bg(rgba(0xffffff2c)).text_color(rgb(theme::TEXT_HI))
                                    })
                                    .when(!selected, |d| {
                                        d.text_color(rgb(theme::TEXT_MID)).hover(|s| {
                                            s.bg(rgba(0xffffff18)).text_color(rgb(theme::TEXT_HI))
                                        })
                                    })
                                    .child(section.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.settings_section = section;
                                        if section == SettingsSection::Performance {
                                            this.refresh_steam_shader_settings(cx);
                                        }
                                        cx.notify();
                                    }))
                            },
                        ))
                        .child(crate::console::glyphs::glyph_badge(
                            family,
                            crate::gamepad::Pad::RB,
                        )),
                )
                .child(
                    div()
                        .id("close-settings")
                        .cursor_pointer()
                        .child(crate::console::glyphs::glyph_badge(
                            family,
                            crate::gamepad::Pad::B,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menu = false;
                            cx.notify();
                        })),
                );

            return div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(theme::SCRIM))
                .p(rems(0.75))
                .child(
                    theme::ink_panel()
                        .size_full()
                        .rounded(rems(1.35))
                        .p(rems(1.2))
                        .flex()
                        .flex_col()
                        .gap(rems(0.75))
                        .child(top_tabs)
                        .child(
                            div()
                                .id("settings-content")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.settings_scroll)
                                .flex()
                                .flex_col()
                                .gap(rems(0.05))
                                .child(body),
                        ),
                );
        }

        let content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(rems(0.6))
            .pl(rems(0.75))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(rems(0.65))
                    .child(
                        div()
                            .id("close-settings")
                            .px(rems(0.55))
                            .py(rems(0.25))
                            .rounded(rems(0.5))
                            .cursor_pointer()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_DIM))
                            .hover(|s| s.text_color(rgb(theme::TEXT_HI)))
                            .child("Esc")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.menu = false;
                                cx.notify();
                            })),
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
                    .gap(rems(0.05))
                    .child(body),
            );

        modal(48., |panel| {
            panel
                .h(rems(35.))
                .max_h(relative(0.84))
                .p(rems(1.8))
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
                .child(content)
        })
    }

    fn settings_general_view(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        let console_active = self.console_mode;
        let focus_row = |idx: usize, d: Stateful<Div>| {
            d.when(console_active, |d| d.min_h(rems(2.55)).py(rems(0.28)))
                .when(focused == Some(idx), |d| {
                    theme::focus_ring(d.bg(rgba(theme::FOCUSED)))
                })
        };
        div()
            .flex()
            .flex_col()
            .child(
                focus_row(
                    0,
                    switch_row(
                        "automatic-game-updates-setting",
                        "Automatic game updates",
                        "Download patches quietly when clients are ready",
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
            .child(divider())
            .child(
                focus_row(
                    1,
                    switch_row(
                        "exit-with-game-setting",
                        "Exit with game",
                        "Quit Raesir as soon as a game starts",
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
            .child(divider())
            .child(
                focus_row(
                    2,
                    switch_row(
                        "close-to-tray-setting",
                        "Close to tray",
                        "Keep Raesir resident for instant game launch",
                        self.backend.close_to_tray(),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_close_to_tray(cx);
                })),
            )
            .child(divider())
            .child(
                focus_row(
                    3,
                    switch_row(
                        "start-with-system-setting",
                        "Start with system",
                        "Launch silently in the background on login",
                        self.backend.start_with_system(),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_start_with_system(cx);
                })),
            )
            .child(divider())
            .child(
                focus_row(
                    4,
                    switch_row(
                        "mod-uri-handlers-setting",
                        "Handle nxm:// & ror2mm:// links",
                        "Send one-click mod downloads straight to Raesir",
                        self.uri_handlers_registered,
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_uri_handlers(cx);
                })),
            )
            .child(divider())
            .child(
                focus_row(
                    5,
                    switch_row(
                        "console-sounds-setting",
                        "Console UI sounds",
                        "Play tactile audio cues during controller navigation",
                        self.backend.console_sounds(),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_console_sounds(!backend.console_sounds());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                })),
            )
            .child(divider())
            .child(
                focus_row(
                    6,
                    switch_row(
                        "console-haptics-setting",
                        "Controller haptics",
                        "Subtle vibration pulse when moving and selecting",
                        self.backend.console_haptics(),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let backend = this.backend.clone();
                    backend.set_console_haptics(!backend.console_haptics());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                })),
            )
            .when(console_active, |d| {
                d.child(divider()).child(
                    focus_row(7, row_shell("exit-console-mode-row"))
                        .cursor_pointer()
                        .child(row_copy(
                            "Exit Console Mode",
                            "Switch back to the desktop window interface",
                        ))
                        .child(action_link("exit-console-mode-action", "Switch"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.menu = false;
                            this.toggle_console_mode(window, cx);
                        })),
                )
            })
    }

    fn settings_performance_view(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        let console_active = self.console_mode;
        let focus_row = |idx: usize, d: Stateful<Div>| {
            d.when(console_active, |d| d.min_h(rems(2.55)).py(rems(0.28)))
                .when(focused == Some(idx), |d| {
                    theme::focus_ring(d.bg(rgba(theme::FOCUSED)))
                })
        };
        let defaults = self.backend.launch_defaults();
        let gm_state = self.backend.gamemode_state();
        let gm_busy = self.gamemode_busy;
        let show_anti_lag = self.show_anti_lag_setting();
        let show_steam_shaders = self.show_steam_shader_settings();
        let shader_state = self.steam_shaders;
        let shader_busy = self.steam_shaders_busy;
        let shader_enabled = shader_state.map_or(true, |s| s.enabled);
        let shader_bg = shader_state.is_some_and(|s| s.background_processing);
        let shader_desc = match shader_state {
            Some(s) if s.disk_usage_bytes > 0 => format!(
                "Pre-compile Steam Vulkan shaders ({} cached)",
                format_shader_cache_size(s.disk_usage_bytes)
            ),
            Some(_) => "Pre-compile Steam Vulkan shaders to reduce stutter".into(),
            None => "Pre-compile Steam Vulkan shaders (starts Steam silently when changed)".into(),
        };
        let idx_after_antilag = |base: usize| if show_anti_lag { base } else { base - 1 };

        div()
            .flex()
            .flex_col()
            .child(
                focus_row(0, row_shell("global-gamemode-row"))
                    .child(row_copy(
                        "GameMode",
                        "Request performance CPU governor during gameplay",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.6))
                            .when(gm_state == GameModeInstallState::NotInstalled, |d| {
                                d.child(
                                    action_link(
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
                                    action_link(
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
                                    .child(theme::filament_switch(defaults.gamemode, true))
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
                d.child(divider()).child(
                    focus_row(
                        1,
                        switch_row(
                            "global-antilag-setting",
                            "Mesa Anti-Lag",
                            "Lower frame queue latency on AMD and Intel GPUs",
                            defaults.anti_lag,
                        ),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_launch_defaults(|d| d.anti_lag = !d.anti_lag, cx);
                    })),
                )
            })
            .child(divider())
            .child(
                focus_row(
                    idx_after_antilag(2),
                    switch_row(
                        "global-wayland-setting",
                        "Native Wayland (Proton)",
                        "Prefer native Wayland driver for supported Proton builds",
                        defaults.wayland,
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_launch_defaults(|d| d.wayland = !d.wayland, cx);
                })),
            )
            .child(divider())
            .child(
                focus_row(
                    idx_after_antilag(3),
                    switch_row(
                        "global-low-latency-setting",
                        "Low-Latency Queue (DXVK)",
                        "Limit swapchain buffering to cut input lag",
                        defaults.low_latency,
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_launch_defaults(|d| d.low_latency = !d.low_latency, cx);
                })),
            )
            .child(divider())
            .child(
                focus_row(idx_after_antilag(4), row_shell("manage-proton-row"))
                    .cursor_pointer()
                    .child(row_copy("Proton", "Manage GE-Proton and custom runtime builds"))
                    .child(action_link("manage-proton-setting", "Manage"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_proton_manager(None, cx);
                    })),
            )
            .child(divider())
            .child(
                focus_row(idx_after_antilag(5), row_shell("configure-mangohud-row"))
                    .cursor_pointer()
                    .child(row_copy("MangoHud", "Frame pacing, FPS counter, and GPU thermals"))
                    .child(action_link("configure-mangohud-setting", "Configure"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_mangohud_settings(None, cx);
                    })),
            )
            .when(show_steam_shaders, |d| {
                d.child(divider())
                    .child(
                        focus_row(
                            idx_after_antilag(6),
                            row_shell("steam-shader-precache-setting")
                                .when(!shader_busy, |s| s.cursor_pointer())
                                .child(row_copy("Steam Shader Pre-Caching", shader_desc))
                                .child(theme::filament_switch(shader_enabled, !shader_busy)),
                        )
                        .when(!shader_busy, |s| {
                            s.on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_steam_shader_enabled(cx);
                            }))
                        }),
                    )
                    .child(divider())
                    .child(
                        focus_row(
                            idx_after_antilag(7),
                            row_shell("steam-shader-bg-setting")
                                .when(shader_enabled && !shader_busy, |s| s.cursor_pointer())
                                .child(row_copy(
                                    "Background Shader Processing",
                                    "Compile Steam Vulkan shaders while idle instead of on launch",
                                ))
                                .child(theme::filament_switch(
                                    shader_bg,
                                    shader_enabled && !shader_busy,
                                )),
                        )
                        .when(shader_enabled && !shader_busy, |s| {
                            s.on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_steam_shader_background(cx);
                            }))
                        }),
                    )
            })
    }

    fn settings_overlay_view(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        let console_active = self.console_mode;
        let focus_row = |idx: usize, d: Stateful<Div>| {
            d.when(console_active, |d| d.min_h(rems(2.55)).py(rems(0.28)))
                .when(focused == Some(idx), |d| {
                    theme::focus_ring(d.bg(rgba(theme::FOCUSED)))
                })
        };
        let overlay_enabled = self.backend.overlay_config().enabled;
        div()
            .flex()
            .flex_col()
            .child(
                focus_row(0, row_shell("in-game-overlay-row"))
                    .child(row_copy(
                        "In-game overlay",
                        "Instant HUD for audio mixer, media, and tools",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.6))
                            .when(overlay_enabled, |d| {
                                d.child(
                                    action_link("configure-overlay-setting", "Configure").on_click(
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
                                    .child(theme::filament_switch(overlay_enabled, true))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_overlay_config(|c| c.enabled = !c.enabled, cx);
                                    })),
                            ),
                    ),
            )
            .child(divider())
            .child(
                focus_row(1, row_shell("configure-replay-row"))
                    .cursor_pointer()
                    .child(row_copy(
                        "Instant Replay",
                        "Continuous background ring buffer for clip saving",
                    ))
                    .child(action_link("configure-replay-setting", "Configure"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_replay_settings(cx);
                    })),
            )
    }

    fn settings_library_view(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        let console_active = self.console_mode;
        let focus_row = |idx: usize, d: Stateful<Div>| {
            d.when(console_active, |d| d.min_h(rems(2.55)).py(rems(0.28)))
                .when(focused == Some(idx), |d| {
                    theme::focus_ring(d.bg(rgba(theme::FOCUSED)))
                })
        };
        div()
            .flex()
            .flex_col()
            .child(
                focus_row(
                    0,
                    switch_row(
                        "always-show-drive-filter-setting",
                        "Always show drive filter",
                        "Keep dual-boot partition switcher visible in the header",
                        self.backend.always_show_drive_filter(),
                    ),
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
            .child(divider())
            .child(
                focus_row(
                    1,
                    switch_row(
                        "always-show-linux-compatibility-setting",
                        "Always show Linux compatibility",
                        "Display ProtonDB ratings on posters and header filters",
                        self.backend.always_show_linux_compatibility(),
                    ),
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
            .child(divider())
            .child(
                focus_row(
                    2,
                    switch_row(
                        "console-on-connect-setting",
                        "Open Console Mode on controller connect",
                        "Enter fullscreen gamepad UI automatically",
                        self.backend.console_on_connect(),
                    ),
                )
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
                focus_row(3, row_shell("configure-providers-row"))
                    .cursor_pointer()
                    .child(row_copy("Providers", "Connected storefronts, clients, and emulators"))
                    .child(action_link("configure-providers-setting", "Configure"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_providers(cx);
                    })),
            )
            .child(divider())
            .child(
                focus_row(4, row_shell("inspect-storage-row"))
                    .cursor_pointer()
                    .child(row_copy("Storage", "Inspect disk usage and clean caches across drives"))
                    .child(action_link("inspect-storage-setting", "Inspect"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_storage_modal(cx);
                    })),
            )
            .child(divider())
            .child(
                focus_row(5, row_shell("open-statistics-row"))
                    .cursor_pointer()
                    .child(row_copy("Statistics", "Playtime trends, genres, and library overview"))
                    .child(action_link("open-statistics-setting", "Open"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_statistics(cx);
                    })),
            )
    }

    fn settings_sync_view(&self, warnings: Vec<String>, cx: &mut Context<Self>) -> Div {
        let focused = self.desktop_pad.focused_settings();
        let console_active = self.console_mode;
        let focus_row = |idx: usize, d: Stateful<Div>| {
            d.when(console_active, |d| d.min_h(rems(2.55)).py(rems(0.28)))
                .when(focused == Some(idx), |d| {
                    theme::focus_ring(d.bg(rgba(theme::FOCUSED)))
                })
        };
        let lan_status = self.backend.lan_share_status();
        let lan_desc = if lan_status.running {
            lan_status
                .urls
                .first()
                .cloned()
                .unwrap_or_else(|| "Running on local network".into())
        } else {
            "Web server for files, ROMs, and copy buttons over Wi-Fi".into()
        };
        let lan_action = if lan_status.running { "Active" } else { "Open" };
        div()
            .flex()
            .flex_col()
            .child(
                focus_row(0, row_shell("configure-sync-row"))
                    .cursor_pointer()
                    .child(row_copy("Sync & Backups", "Cloud save snapshots and cross-device sync"))
                    .child(action_link("configure-sync-setting", "Configure"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_sync_modal(cx);
                    })),
            )
            .child(divider())
            .child(
                focus_row(1, row_shell("configure-lan-share-row"))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.1))
                            .child(
                                div()
                                    .whitespace_normal()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(rems(1.15))
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child("LAN Share"),
                            )
                            .child(
                                div()
                                    .whitespace_normal()
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .text_color(if lan_status.running {
                                        rgb(0x8be0b0)
                                    } else {
                                        rgb(theme::TEXT_DIM)
                                    })
                                    .child(lan_desc),
                            ),
                    )
                    .child(action_link("configure-lan-share-setting", lan_action))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_lan_share_modal(cx);
                    })),
            )
            .when(raesir_backend::mods::nexus_account::configured(), |d| {
                d.child(divider()).child(
                    div()
                        .rounded(rems(0.75))
                        .px(rems(0.65))
                        .py(rems(0.45))
                        .when(focused == Some(2), |d| {
                            d.bg(rgba(theme::FOCUSED))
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
                        .py(rems(0.45))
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
                                        .text_color(rgb(theme::WARNING)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(rgb(theme::WARNING))
                                        .whitespace_normal()
                                        .child(wrap_warning_paths(&warning)),
                                )
                        })),
                )
            })
    }
}
