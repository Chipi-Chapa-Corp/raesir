use crate::{
    Launcher,
    icons::icon,
    views::{secondary_button, danger_button, choice_chip, modal, setting_switch, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::mangohud::{
    HudPosition, MangoHudConfig, MangoHudInstallState, MangoHudPreset,
};

const FPS_LIMIT_CHOICES: [Option<u32>; 7] = [
    None,
    Some(30),
    Some(60),
    Some(90),
    Some(120),
    Some(144),
    Some(240),
];

pub(crate) struct MangoHudModalState {
    pub config: MangoHudConfig,
    pub install_state: MangoHudInstallState,
    pub installing: bool,
    pub return_to_game_settings: Option<String>,
    pub scroll: ScrollHandle,
}

fn metric_check(
    id: impl Into<ElementId>,
    label: &'static str,
    checked: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(relative(0.47))
        .flex()
        .items_center()
        .gap(rems(0.55))
        .px(rems(0.6))
        .py(rems(0.4))
        .rounded(rems(0.6))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xffffff12)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(rems(1.15))
                .flex_none()
                .rounded(rems(0.3))
                .border_1()
                .border_color(rgba(0xffffff70))
                .when(checked, |d| {
                    d.bg(rgb(0xf0f8f3)).border_color(rgb(0xf0f8f3)).child(
                        icon("check")
                            .size(rems(0.9))
                            .text_color(rgb(0x1c1c1c)),
                    )
                }),
        )
        .child(div().child(label))
}

impl Launcher {
    pub(crate) fn open_mangohud_settings(
        &mut self,
        return_to_game: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.menu = false;
        self.game_menu = None;
        self.mangohud_modal = Some(MangoHudModalState {
            config: self.backend.mangohud_config(),
            install_state: self.backend.mangohud_state(),
            installing: false,
            return_to_game_settings: return_to_game,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    fn install_mangohud(&mut self, cx: &mut Context<Self>) {
        if self.mangohud_modal.as_ref().is_none_or(|s| s.installing) {
            return;
        }
        if let Some(state) = &mut self.mangohud_modal {
            state.installing = true;
        }
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.install_mangohud() })
                .await;
            this.update(cx, |this, cx| {
                let next_state = this.backend.mangohud_state();
                if let Some(state) = &mut this.mangohud_modal {
                    state.installing = false;
                    state.install_state = next_state;
                }
                match result {
                    Ok(()) => this.notice("MangoHud installed.".into(), cx),
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn uninstall_mangohud(&mut self, cx: &mut Context<Self>) {
        if self.mangohud_modal.as_ref().is_none_or(|s| s.installing) {
            return;
        }
        if let Some(state) = &mut self.mangohud_modal {
            state.installing = true;
        }
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.uninstall_mangohud() })
                .await;
            this.update(cx, |this, cx| {
                let next_state = this.backend.mangohud_state();
                if let Some(state) = &mut this.mangohud_modal {
                    state.installing = false;
                    state.install_state = next_state;
                }
                match result {
                    Ok(()) => this.notice("MangoHud uninstalled.".into(), cx),
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_mangohud_settings(&mut self, cx: &mut Context<Self>) {
        let return_key = self
            .mangohud_modal
            .take()
            .and_then(|s| s.return_to_game_settings);
        if let Some(key) = return_key {
            self.open_launch_settings(key, cx);
        }
        cx.notify();
    }

    fn update_mangohud(
        &mut self,
        mutate: impl FnOnce(&mut MangoHudConfig),
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.mangohud_modal else {
            return;
        };
        mutate(&mut state.config);
        let next = state.config.clone();
        if let Err(err) = self.backend.set_mangohud_config(next) {
            self.notice(err, cx);
        }
        cx.notify();
    }

    pub(crate) fn mangohud_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.mangohud_modal else {
            return div().into_any_element();
        };
        let cfg = &state.config;
        let font_pct = (cfg.font_scale * 100.0).round() as i32;
        let opacity_pct = (cfg.opacity * 100.0).round() as i32;

        let console_active = self.console_mode;
        modal(40., |panel| {
            panel
                .when(console_active, |p| {
                    p.w(relative(0.86)).max_h(relative(0.92))
                })
                .when(!console_active, |p| p.max_h(relative(0.85)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.25))
                                .child("MangoHud"),
                        )
                        .child(
                            crate::console::glyphs::modal_close_button(
                                "close-mangohud",
                                console_active,
                                self.gamepad_family,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_mangohud_settings(cx)
                            })),
                        ),
                )
                .when(!state.install_state.available(), |d| {
                    let installing = state.installing;
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.75))
                            .px(rems(0.85))
                            .py(rems(0.6))
                            .rounded(rems(0.85))
                            .bg(rgba(0xffffff12))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_color(rgb(0xdce6e1))
                                    .child("MangoHud is not installed yet."),
                            )
                            .child(
                                secondary_button(
                                    "install-mangohud",
                                    if installing {
                                        "Installing…"
                                    } else {
                                        "Install MangoHud"
                                    },
                                )
                                .when(!installing, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| {
                                        this.install_mangohud(cx);
                                    }))
                                }),
                            ),
                    )
                })
                .when(state.install_state == MangoHudInstallState::Managed, |d| {
                    let busy = state.installing;
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.75))
                            .px(rems(0.85))
                            .py(rems(0.55))
                            .rounded(rems(0.85))
                            .bg(rgba(0xffffff0f))
                            .child(
                                div()
                                    .text_color(rgb(0xb4c0ba))
                                    .child("Installed via Raesir"),
                            )
                            .child(
                                danger_button(
                                    "uninstall-mangohud",
                                    if busy { "Removing…" } else { "Uninstall" },
                                )
                                .when(!busy, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| {
                                        this.uninstall_mangohud(cx);
                                    }))
                                }),
                            ),
                    )
                })
                .child(
                    div()
                        .id("mangohud-modal-scroll")
                        .w_full()
                        .max_h(rems(32.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.8))
                                .child(
                                    setting_switch(
                                        "mangohud-global-enabled",
                                        "Enable MangoHud by default",
                                        cfg.enabled,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_mangohud(|c| c.enabled = !c.enabled, cx);
                                    })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.4))
                                        .child(
                                            div()
                                                .text_color(rgb(0xb4c0ba))
                                                .child("Preset"),
                                        )
                                        .child(div().flex().flex_wrap().gap(rems(0.35)).children(
                                            MangoHudPreset::ALL.into_iter().enumerate().map(
                                                |(idx, preset)| {
                                                    choice_chip(
                                                        ("mh-preset", idx),
                                                        preset.label(),
                                                        cfg.preset == preset,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| c.apply_preset(preset),
                                                            cx,
                                                        );
                                                    }))
                                                },
                                            ),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.3))
                                        .child(
                                            div()
                                                .text_color(rgb(0xb4c0ba))
                                                .child("Metrics"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(rems(0.25))
                                                .child(
                                                    metric_check("mh-fps", "FPS", cfg.fps)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.fps = !c.fps;
                                                                    c.preset =
                                                                        MangoHudPreset::Custom;
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-ft-graph",
                                                        "Frametime graph",
                                                        cfg.frametime_graph,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.frametime_graph =
                                                                    !c.frametime_graph;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-ft-ms",
                                                        "Frametime (ms)",
                                                        cfg.frametime_ms,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.frametime_ms = !c.frametime_ms;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-gpu",
                                                        "GPU load",
                                                        cfg.gpu_stats,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.gpu_stats = !c.gpu_stats;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-gpu-temp",
                                                        "GPU temp",
                                                        cfg.gpu_temp,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.gpu_temp = !c.gpu_temp;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-cpu",
                                                        "CPU load",
                                                        cfg.cpu_stats,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.cpu_stats = !c.cpu_stats;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-cpu-temp",
                                                        "CPU temp",
                                                        cfg.cpu_temp,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.cpu_temp = !c.cpu_temp;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check("mh-vram", "VRAM", cfg.vram)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.vram = !c.vram;
                                                                    c.preset =
                                                                        MangoHudPreset::Custom;
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    metric_check("mh-ram", "RAM", cfg.ram)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.ram = !c.ram;
                                                                    c.preset =
                                                                        MangoHudPreset::Custom;
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-gpu-pwr",
                                                        "GPU power",
                                                        cfg.gpu_power,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.gpu_power = !c.gpu_power;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-battery",
                                                        "Battery",
                                                        cfg.battery,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.battery = !c.battery;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    metric_check(
                                                        "mh-wine",
                                                        "Wine / Proton",
                                                        cfg.wine,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| {
                                                                c.wine = !c.wine;
                                                                c.preset = MangoHudPreset::Custom;
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.4))
                                        .child(
                                            div()
                                                .text_color(rgb(0xb4c0ba))
                                                .child("Position"),
                                        )
                                        .child(div().flex().flex_wrap().gap(rems(0.35)).children(
                                            HudPosition::ALL.into_iter().enumerate().map(
                                                |(idx, pos)| {
                                                    choice_chip(
                                                        ("mh-pos", idx),
                                                        pos.label(),
                                                        cfg.position == pos,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| c.position = pos,
                                                            cx,
                                                        );
                                                    }))
                                                },
                                            ),
                                        )),
                                )
                                .child(
                                    setting_switch(
                                        "mh-horizontal",
                                        "Horizontal bar layout",
                                        cfg.horizontal,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_mangohud(
                                            |c| {
                                                c.horizontal = !c.horizontal;
                                                c.preset = MangoHudPreset::Custom;
                                            },
                                            cx,
                                        );
                                    })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child("Font scale")
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.4))
                                                .child(
                                                    text_button("mh-font-down", "−")
                                                        .px(rems(0.65))
                                                        .py(rems(0.2))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.font_scale = (c.font_scale
                                                                        - 0.05)
                                                                        .clamp(0.7, 1.5);
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .w(rems(3.2))
                                                        .text_center()
                                                        .child(format!("{font_pct}%")),
                                                )
                                                .child(
                                                    text_button("mh-font-up", "+")
                                                        .px(rems(0.65))
                                                        .py(rems(0.2))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.font_scale = (c.font_scale
                                                                        + 0.05)
                                                                        .clamp(0.7, 1.5);
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child("Background opacity")
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.4))
                                                .child(
                                                    text_button("mh-alpha-down", "−")
                                                        .px(rems(0.65))
                                                        .py(rems(0.2))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.opacity = (c.opacity - 0.1)
                                                                        .clamp(0.0, 0.9);
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .w(rems(3.2))
                                                        .text_center()
                                                        .child(format!("{opacity_pct}%")),
                                                )
                                                .child(
                                                    text_button("mh-alpha-up", "+")
                                                        .px(rems(0.65))
                                                        .py(rems(0.2))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.update_mangohud(
                                                                |c| {
                                                                    c.opacity = (c.opacity + 0.1)
                                                                        .clamp(0.0, 0.9);
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.4))
                                        .child(
                                            div()
                                                .text_color(rgb(0xb4c0ba))
                                                .child("Global FPS limit"),
                                        )
                                        .child(div().flex().flex_wrap().gap(rems(0.35)).children(
                                            FPS_LIMIT_CHOICES.into_iter().enumerate().map(
                                                |(idx, limit)| {
                                                    let label = match limit {
                                                        Some(n) => format!("{n}"),
                                                        None => "Off".into(),
                                                    };
                                                    choice_chip(
                                                        ("mh-fps-limit", idx),
                                                        label,
                                                        cfg.fps_limit == limit,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.update_mangohud(
                                                            |c| c.fps_limit = limit,
                                                            cx,
                                                        );
                                                    }))
                                                },
                                            ),
                                        )),
                                ),
                        ),
                )
        })
        .into_any_element()
    }
}
