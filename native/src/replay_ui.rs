use crate::{
    Launcher,
    icons::icon,
    views::{modal, switch_pill, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::{
    overlay::config::{ChordButton, HOTKEY_PRESETS, OverlayConfig, OverlayEdge},
    replay::{
        backend::{BackendCapability, ReplayStatus},
        config::{
            ALLOWED_FPS, AUDIO_BITRATE_PRESETS, DURATION_PRESETS, ReplayAudio, ReplayCodec,
            ReplayConfig, ReplayContainer, ReplayEncoder, ReplayQuality, ReplayResolution,
            ReplayStorage,
        },
        plan::{Encoding, estimate, format_bytes},
    },
};

pub(crate) fn chip_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .px(rems(0.85))
        .py(rems(0.38))
        .text_size(rems(0.92))
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(rgba(0xdcece4f2))
                .text_color(rgb(0x101010))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!selected, |d| {
            d.bg(rgba(0xffffff14))
                .text_color(rgb(0xe8f2ec))
                .hover(|s| s.bg(rgba(0xffffff24)))
        })
        .child(label.into())
}

pub(crate) fn section_row(label: &'static str, controls: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(1.))
        .py(rems(0.35))
        .child(
            div()
                .text_size(rems(0.95))
                .text_color(rgb(0xd8e6de))
                .child(label),
        )
        .child(controls)
}

pub(crate) fn chip_group(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap(rems(0.35))
        .children(children)
}

pub(crate) fn memory_estimate_bar(
    opts: &raesir_backend::replay::config::ReplayOptions,
    capability: Option<&BackendCapability>,
) -> Div {
    let info = capability.and_then(BackendCapability::info);
    let (screen_w, screen_h) = info
        .and_then(|i| i.screens.first())
        .map_or((2560, 1440), |s| (s.width, s.height));
    let vendor = info.map_or("nvidia", |i| i.vendor.as_str());
    let codec = info
        .and_then(|i| i.codec_for(opts.codec))
        .unwrap_or(opts.codec);
    let vulkan = info.is_some_and(|i| i.uses_vulkan(opts.encoder, codec));
    let est = estimate(
        opts,
        Encoding {
            codec,
            vulkan,
            lossless: opts.is_lossless(),
        },
        screen_w,
        screen_h,
        vendor,
    );
    let metric = |label: &'static str, value: String| {
        div()
            .flex()
            .flex_col()
            .gap(rems(0.1))
            .child(
                div()
                    .text_size(rems(0.78))
                    .text_color(rgb(0x95a89e))
                    .child(label),
            )
            .child(
                div()
                    .text_size(rems(0.95))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xf0f8f3))
                    .child(value),
            )
    };
    div()
        .rounded(rems(1.))
        .bg(rgba(0xffffff0f))
        .px(rems(1.))
        .py(rems(0.7))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(rems(0.9))
        .child(metric("RAM", format_bytes(est.ram_bytes)))
        .child(metric("VRAM", format_bytes(est.vram_bytes)))
        .child(metric("Clip size", format_bytes(est.file_bytes)))
        .child(metric(
            "Output",
            format!(
                "{}×{} · {:.1} Mb/s",
                est.width,
                est.height,
                est.video_kbps as f64 / 1000.
            ),
        ))
        .when(est.disk_bytes_per_sec > 0, |d| {
            d.child(metric(
                "Disk write",
                format!("{}/s", format_bytes(est.disk_bytes_per_sec)),
            ))
        })
}

impl Launcher {
    pub(crate) fn open_replay_settings(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.replay_modal_open = true;
        self.refresh_replay_capability(cx);
        cx.notify();
    }

    pub(crate) fn open_overlay_settings(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.overlay_modal_open = true;
        cx.notify();
    }

    pub(crate) fn refresh_replay_capability(&mut self, cx: &mut Context<Self>) {
        if self.replay_probe_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        self.replay_probe_task = Some(cx.spawn(async move |this, cx| {
            let cap = cx
                .background_executor()
                .spawn(async move { backend.detect_replay_capability() })
                .await;
            this.update(cx, |this, cx| {
                this.replay_capability = Some(cap);
                this.replay_probe_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn update_replay_config(
        &mut self,
        mutate: impl FnOnce(&mut ReplayConfig),
        cx: &mut Context<Self>,
    ) {
        let mut config = self.backend.replay_config();
        mutate(&mut config);
        if let Err(error) = self.backend.set_replay_config(config) {
            self.notice(error, cx);
            return;
        }
        self.sync_replay_runtime(cx);
        cx.notify();
    }

    pub(crate) fn update_overlay_config(
        &mut self,
        mutate: impl FnOnce(&mut OverlayConfig),
        cx: &mut Context<Self>,
    ) {
        let mut config = self.backend.overlay_config();
        mutate(&mut config);
        if let Err(error) = self.backend.set_overlay_config(config) {
            self.notice(error, cx);
            return;
        }
        self.sync_overlay_watcher(cx);
        cx.notify();
    }

    pub(crate) fn choose_replay_save_dir(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Instant Replay save folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = paths.await;
            this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                {
                    this.update_replay_config(|cfg| cfg.options.save_dir = Some(path), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn replay_settings_modal(&self, cx: &mut Context<Self>) -> Div {
        let cfg = self.backend.replay_config();
        let opts = &cfg.options;
        let cap = self
            .replay_capability
            .clone()
            .or_else(|| self.backend.cached_replay_capability());
        let status = self.backend.replay_status();

        let status_pill = match (&cap, &status) {
            (_, ReplayStatus::Recording { monitor, codec, vulkan, lossless }) => {
                let tag = if *lossless {
                    "Lossless"
                } else if *vulkan {
                    "Vulkan Video"
                } else {
                    "GPU"
                };
                div()
                    .rounded(rems(0.9))
                    .bg(rgba(0x9ff4bc26))
                    .px(rems(0.9))
                    .py(rems(0.55))
                    .text_size(rems(0.9))
                    .text_color(rgb(0xbff8d2))
                    .child(format!(
                        "Recording {monitor} · {} ({tag})",
                        codec.label()
                    ))
            }
            (Some(BackendCapability::Ready { backend_name, info }), _) => div()
                .rounded(rems(0.9))
                .bg(rgba(0x9ff4bc1a))
                .px(rems(0.9))
                .py(rems(0.55))
                .text_size(rems(0.9))
                .text_color(rgb(0xbff8d2))
                .child(format!(
                    "{backend_name} {} · {} GPU · {} hardware monitor(s)",
                    info.version_text(),
                    info.vendor.to_uppercase(),
                    info.screens.len()
                )),
            (Some(BackendCapability::Unavailable { reason, .. }), _) => div()
                .rounded(rems(0.9))
                .bg(rgba(0xffb86c22))
                .px(rems(0.9))
                .py(rems(0.55))
                .text_size(rems(0.9))
                .text_color(rgb(0xf4d4a6))
                .whitespace_normal()
                .child(reason.clone()),
            (None, _) => div()
                .rounded(rems(0.9))
                .bg(rgba(0xffffff12))
                .px(rems(0.9))
                .py(rems(0.55))
                .text_size(rems(0.9))
                .text_color(rgb(0xaabdb4))
                .child("Probing GPU video encoders…"),
        };

        let save_dir_text = opts
            .resolved_save_dir(&self.backend.data)
            .to_string_lossy()
            .into_owned();
        let bitrate_label = opts
            .custom_bitrate_kbps
            .map(|k| format!("{} Mb/s", k / 1000))
            .unwrap_or_else(|| "Auto".into());
        let replay_hotkeys = ["Alt+F10", "Ctrl+Shift+S", "Ctrl+Shift+R", "F10"];

        modal(44., |dialog| {
            dialog
                .max_h(relative(0.9))
                .gap(rems(0.85))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(rems(1.2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Instant Replay"),
                        )
                        .child(
                            crate::header::button("close-replay-modal", "close", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.replay_modal_open = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(status_pill)
                .child(memory_estimate_bar(opts, cap.as_ref()))
                .child(
                    div()
                        .id("replay-settings-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.replay_scroll)
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .pr(rems(0.3))
                        .child(
                            div()
                                .id("replay-global-enabled")
                                .flex()
                                .items_center()
                                .justify_between()
                                .py(rems(0.35))
                                .cursor_pointer()
                                .child("Enable Instant Replay globally")
                                .child(switch_pill(cfg.enabled))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_replay_config(|c| c.enabled = !c.enabled, cx);
                                })),
                        )
                        .child(section_row(
                            "Buffer duration",
                            chip_group(DURATION_PRESETS.into_iter().map(|secs| {
                                let label = if secs >= 60 {
                                    format!("{}m", secs / 60)
                                } else {
                                    format!("{secs}s")
                                };
                                chip_button(("dur", secs as usize), label, opts.duration_secs == secs)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| c.options.duration_secs = secs,
                                            cx,
                                        );
                                    }))
                            })),
                        ))
                        .child(section_row(
                            "Frame rate",
                            chip_group(ALLOWED_FPS.into_iter().map(|fps| {
                                chip_button(
                                    ("fps", fps as usize),
                                    format!("{fps} FPS"),
                                    opts.fps == fps,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_replay_config(|c| c.options.fps = fps, cx);
                                }))
                            })),
                        ))
                        .child(section_row(
                            "Resolution",
                            chip_group(ReplayResolution::ALL.into_iter().enumerate().map(
                                |(i, res)| {
                                    chip_button(("res", i), res.label(), opts.resolution == res)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.update_replay_config(
                                                |c| c.options.resolution = res,
                                                cx,
                                            );
                                        }))
                                },
                            )),
                        ))
                        .child(section_row(
                            "Codec",
                            chip_group(ReplayCodec::ALL.into_iter().enumerate().map(|(i, codec)| {
                                chip_button(("codec", i), codec.label(), opts.codec == codec)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| c.options.codec = codec,
                                            cx,
                                        );
                                    }))
                            })),
                        ))
                        .child(section_row(
                            "Quality",
                            chip_group(ReplayQuality::ALL.into_iter().enumerate().map(
                                |(i, quality)| {
                                    chip_button(
                                        ("quality", i),
                                        quality.label(),
                                        opts.quality == quality,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| {
                                                c.options.quality = quality;
                                                if quality.is_lossless() {
                                                    c.options.custom_bitrate_kbps = None;
                                                }
                                            },
                                            cx,
                                        );
                                    }))
                                },
                            )),
                        ))
                        .child(section_row(
                            "Hardware encoder",
                            chip_group(ReplayEncoder::ALL.into_iter().enumerate().map(
                                |(i, enc)| {
                                    chip_button(("enc", i), enc.label(), opts.encoder == enc)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.update_replay_config(
                                                |c| c.options.encoder = enc,
                                                cx,
                                            );
                                        }))
                                },
                            )),
                        ))
                        .child(section_row(
                            "Container",
                            chip_group(ReplayContainer::ALL.into_iter().enumerate().map(
                                |(i, cont)| {
                                    chip_button(
                                        ("cont", i),
                                        cont.label(),
                                        opts.effective_container() == cont,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| c.options.container = cont,
                                            cx,
                                        );
                                    }))
                                },
                            )),
                        ))
                        .when(!opts.is_lossless(), |d| {
                            d.child(section_row(
                                "Bitrate override",
                                chip_group([
                                    chip_button(
                                        "bitrate-auto",
                                        "Auto",
                                        opts.custom_bitrate_kbps.is_none(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| c.options.custom_bitrate_kbps = None,
                                            cx,
                                        );
                                    })),
                                    chip_button("bitrate-minus", "−5 Mb/s", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.update_replay_config(
                                                |c| {
                                                    let cur =
                                                        c.options.custom_bitrate_kbps.unwrap_or(20_000);
                                                    c.options.custom_bitrate_kbps =
                                                        Some(cur.saturating_sub(5_000).max(2_000));
                                                },
                                                cx,
                                            );
                                        }),
                                    ),
                                    chip_button(
                                        "bitrate-val",
                                        bitrate_label.clone(),
                                        opts.custom_bitrate_kbps.is_some(),
                                    ),
                                    chip_button("bitrate-plus", "+5 Mb/s", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.update_replay_config(
                                                |c| {
                                                    let cur =
                                                        c.options.custom_bitrate_kbps.unwrap_or(15_000);
                                                    c.options.custom_bitrate_kbps =
                                                        Some((cur + 5_000).min(150_000));
                                                },
                                                cx,
                                            );
                                        }),
                                    ),
                                ]),
                            ))
                        })
                        .child(section_row(
                            "Ring buffer storage",
                            chip_group(ReplayStorage::ALL.into_iter().enumerate().map(
                                |(i, storage)| {
                                    chip_button(
                                        ("storage", i),
                                        storage.label(),
                                        opts.storage == storage,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| c.options.storage = storage,
                                            cx,
                                        );
                                    }))
                                },
                            )),
                        ))
                        .child(section_row(
                            "Audio tracks",
                            chip_group(ReplayAudio::ALL.into_iter().enumerate().map(
                                |(i, audio)| {
                                    chip_button(("audio", i), audio.label(), opts.audio == audio)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.update_replay_config(
                                                |c| c.options.audio = audio,
                                                cx,
                                            );
                                        }))
                                },
                            )),
                        ))
                        .child(section_row(
                            "Audio bitrate",
                            chip_group(AUDIO_BITRATE_PRESETS.into_iter().map(|ab| {
                                chip_button(
                                    ("ab", ab as usize),
                                    format!("{ab} kb/s"),
                                    opts.audio_bitrate_kbps == ab,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_replay_config(
                                        |c| c.options.audio_bitrate_kbps = ab,
                                        cx,
                                    );
                                }))
                            })),
                        ))
                        .child(
                            div()
                                .id("replay-mic-toggle")
                                .flex()
                                .items_center()
                                .justify_between()
                                .py(rems(0.35))
                                .cursor_pointer()
                                .child("Include microphone track")
                                .child(switch_pill(opts.microphone))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_replay_config(
                                        |c| c.options.microphone = !c.options.microphone,
                                        cx,
                                    );
                                })),
                        )
                        .child(section_row(
                            "Save replay hotkey",
                            chip_group(replay_hotkeys.into_iter().enumerate().map(|(i, hk)| {
                                chip_button(("rhk", i), hk, cfg.save_hotkey == hk).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.update_replay_config(
                                            |c| c.save_hotkey = hk.to_owned(),
                                            cx,
                                        );
                                    }),
                                )
                            })),
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.8))
                                .py(rems(0.35))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.1))
                                        .child(
                                            div()
                                                .text_size(rems(0.95))
                                                .text_color(rgb(0xd8e6de))
                                                .child("Save directory"),
                                        )
                                        .child(
                                            div()
                                                .text_size(rems(0.82))
                                                .text_color(rgb(0x93a89d))
                                                .truncate()
                                                .child(save_dir_text),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(rems(0.35))
                                        .child(
                                            chip_button("choose-replay-dir", "Choose…", false)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.choose_replay_save_dir(cx);
                                                })),
                                        )
                                        .when(opts.save_dir.is_some(), |d| {
                                            d.child(
                                                chip_button("reset-replay-dir", "Default", false)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.update_replay_config(
                                                            |c| c.options.save_dir = None,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        }),
                                ),
                        ),
                )
        })
    }

    pub(crate) fn overlay_settings_modal(&self, cx: &mut Context<Self>) -> Div {
        let cfg = self.backend.overlay_config();
        let replay_cfg = self.backend.replay_config();
        let gamepad_label = if cfg!(windows) {
            "Gamepad chord (Back + Start)"
        } else {
            "Controller Guide button"
        };

        modal(36., |dialog| {
            dialog
                .gap(rems(0.85))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(rems(1.2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("In-Game Overlay"),
                        )
                        .child(
                            crate::header::button("close-overlay-modal", "close", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.overlay_modal_open = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(
                    div()
                        .rounded(rems(0.9))
                        .bg(rgba(0xffffff0f))
                        .px(rems(0.9))
                        .py(rems(0.55))
                        .text_size(rems(0.88))
                        .text_color(rgb(0xb8cbc1))
                        .child(format!(
                            "Trigger: {} · Save clip: {}",
                            cfg.trigger_summary(),
                            cfg.replay_chord_label()
                        )),
                )
                .child(section_row(
                    "Capsule edge",
                    chip_group(OverlayEdge::ALL.into_iter().enumerate().map(|(i, edge)| {
                        chip_button(("edge", i), edge.label(), cfg.edge == edge).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.update_overlay_config(|c| c.edge = edge, cx);
                            }),
                        )
                    })),
                ))
                .child(section_row(
                    "Keyboard hotkey",
                    chip_group(HOTKEY_PRESETS.into_iter().enumerate().map(|(i, hk)| {
                        chip_button(("ohk", i), hk, cfg.toggle_hotkey == hk).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.update_overlay_config(|c| c.toggle_hotkey = hk.to_owned(), cx);
                            }),
                        )
                    })),
                ))
                .child(
                    div()
                        .id("overlay-gamepad-chord")
                        .flex()
                        .items_center()
                        .justify_between()
                        .py(rems(0.35))
                        .cursor_pointer()
                        .child(gamepad_label)
                        .child(switch_pill(cfg.gamepad_chord_enabled))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.update_overlay_config(
                                |c| c.gamepad_chord_enabled = !c.gamepad_chord_enabled,
                                cx,
                            );
                        })),
                )
                .child(section_row(
                    "Replay chord button",
                    chip_group(ChordButton::ALL.into_iter().enumerate().map(|(i, btn)| {
                        chip_button(
                            ("rchord", i),
                            btn.label(),
                            cfg.replay_chord_button == btn,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_overlay_config(|c| c.replay_chord_button = btn, cx);
                        }))
                    })),
                ))
                .child(section_row(
                    "Screenshot chord button",
                    chip_group(ChordButton::ALL.into_iter().enumerate().map(|(i, btn)| {
                        chip_button(
                            ("schord", i),
                            btn.label(),
                            cfg.screenshot_chord_button == btn,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_overlay_config(|c| c.screenshot_chord_button = btn, cx);
                        }))
                    })),
                ))
                .child(
                    div()
                        .id("overlay-toasts-toggle")
                        .flex()
                        .items_center()
                        .justify_between()
                        .py(rems(0.35))
                        .cursor_pointer()
                        .child("Corner toast pills (achievements & replays)")
                        .child(switch_pill(cfg.show_toasts))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.update_overlay_config(|c| c.show_toasts = !c.show_toasts, cx);
                        })),
                )
                .child(
                    div()
                        .pt(rems(0.5))
                        .border_t_1()
                        .border_color(rgba(0xffffff1a))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.5))
                        .child(
                            text_button(
                                "overlay-open-replay-cfg",
                                if replay_cfg.enabled {
                                    "Instant Replay (On)…"
                                } else {
                                    "Instant Replay…"
                                },
                            )
                            .child(icon("next").size(rems(0.9)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlay_modal_open = false;
                                this.open_replay_settings(cx);
                            })),
                        )
                        .child(
                            chip_button("preview-overlay-capsule", "Toggle overlay", false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_modal_open = false;
                                    this.toggle_overlay_window(cx);
                                })),
                        ),
                )
        })
    }
}
