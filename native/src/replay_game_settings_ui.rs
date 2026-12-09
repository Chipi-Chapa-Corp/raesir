use crate::{
    Launcher,
    replay_ui::{chip_button, chip_group, memory_estimate_bar, section_row},
    views::modal,
};
use gpui::{prelude::*, *};
use raesir_backend::{
    model::LibraryGame,
    replay::config::{
        ALLOWED_FPS, DURATION_PRESETS, GameReplayOverride, ReplayAudio, ReplayCodec,
        ReplayQuality, ReplayResolution, ReplayStorage,
    },
};
use std::sync::Arc;

impl Launcher {
    pub(crate) fn open_replay_game_settings(&mut self, game: Arc<LibraryGame>, cx: &mut Context<Self>) {
        self.game_menu = None;
        self.menu = false;
        self.replay_game_settings = Some(game);
        if self.replay_capability.is_none() {
            self.refresh_replay_capability(cx);
        }
        cx.notify();
    }

    fn update_game_replay_override(
        &mut self,
        game_key: String,
        mutate: impl FnOnce(&mut GameReplayOverride),
        cx: &mut Context<Self>,
    ) {
        self.update_replay_config(
            |cfg| {
                let mut ov = cfg.game_override(&game_key);
                mutate(&mut ov);
                cfg.set_game_override(game_key, ov);
            },
            cx,
        );
    }

    pub(crate) fn replay_game_settings_modal(&self, cx: &mut Context<Self>) -> Div {
        let Some(game) = self.replay_game_settings.clone() else {
            return div();
        };
        let key = game.key.clone();
        let cfg = self.backend.replay_config();
        let ov = cfg.game_override(&key);
        let resolved = cfg.resolve_for_game(&key);
        let cap = self
            .replay_capability
            .clone()
            .or_else(|| self.backend.cached_replay_capability());
        let captures = self.backend.replay_game_captures(&key);
        let notes = self.backend.replay_game_notes(&key);

        let k_mode = key.clone();
        let k_dur = key.clone();
        let k_fps = key.clone();
        let k_res = key.clone();
        let k_codec = key.clone();
        let k_qual = key.clone();
        let k_stor = key.clone();
        let k_audio = key.clone();
        let k_mic = key.clone();
        let k_reset = key.clone();

        modal(42., |dialog| {
            dialog
                .max_h(relative(0.88))
                .gap(rems(0.8))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.8))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(rems(0.1))
                                .child(
                                    div()
                                        .text_size(rems(1.15))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(game.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.95))
                                        .text_color(rgb(0xb4c0ba))
                                        .child(format!(
                                            "Per-game Instant Replay · {} capture(s) · {} note(s)",
                                            captures.len(),
                                            notes.len()
                                        )),
                                ),
                        )
                        .child(
                            crate::header::button("close-replay-game-settings", "close", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.replay_game_settings = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child({
                    let meta_key = key.clone();
                    let launch_key = key.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.4))
                        .child(
                            div()
                                .id("replay-switch-to-metadata-settings")
                                .px(rems(0.75))
                                .py(rems(0.35))
                                .rounded_full()
                                .cursor_pointer()
                                .text_size(rems(0.95))
                                .bg(rgba(0xffffff12))
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .text_color(rgb(0xc8d2cd))
                                .child("Cover & metadata")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.replay_game_settings = None;
                                    this.open_game_settings(&meta_key, window, cx);
                                })),
                        )
                        .child(
                            div()
                                .id("replay-switch-to-launch-settings")
                                .px(rems(0.75))
                                .py(rems(0.35))
                                .rounded_full()
                                .cursor_pointer()
                                .text_size(rems(0.95))
                                .bg(rgba(0xffffff12))
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .text_color(rgb(0xc8d2cd))
                                .child("Launch & compatibility")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.replay_game_settings = None;
                                    this.open_launch_settings(launch_key.clone(), cx);
                                })),
                        )
                        .child(
                            div()
                                .px(rems(0.75))
                                .py(rems(0.35))
                                .rounded_full()
                                .text_size(rems(0.95))
                                .bg(rgba(0xffffff28))
                                .text_color(rgb(0xf0f8f3))
                                .child("Instant Replay"),
                        )
                })
                .child(memory_estimate_bar(&resolved.options, cap.as_ref()))
                .child(
                    div()
                        .id("replay-game-settings-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.replay_game_settings_scroll)
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .pr(rems(0.3))
                        .child(section_row(
                            "Instant Replay",
                            chip_group([
                                (None, if cfg.enabled { "Global (On)" } else { "Global (Off)" }),
                                (Some(true), "Always on"),
                                (Some(false), "Disabled"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (mode, label))| {
                                let k = k_mode.clone();
                                chip_button(("g-mode", i), label, ov.enabled == mode).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.update_game_replay_override(
                                            k.clone(),
                                            |o| o.enabled = mode,
                                            cx,
                                        );
                                    }),
                                )
                            })),
                        ))
                        .child(section_row(
                            "Duration",
                            chip_group(
                                std::iter::once((None, "Inherit".to_owned()))
                                    .chain(DURATION_PRESETS.into_iter().map(|s| {
                                        let label = if s >= 60 {
                                            format!("{}m", s / 60)
                                        } else {
                                            format!("{s}s")
                                        };
                                        (Some(s), label)
                                    }))
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_dur.clone();
                                        chip_button(("g-dur", i), label, ov.duration_secs == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.duration_secs = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Frame rate",
                            chip_group(
                                std::iter::once((None, "Inherit".to_owned()))
                                    .chain(
                                        ALLOWED_FPS
                                            .into_iter()
                                            .map(|f| (Some(f), format!("{f}"))),
                                    )
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_fps.clone();
                                        chip_button(("g-fps", i), label, ov.fps == val).on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.fps = val,
                                                    cx,
                                                );
                                            }),
                                        )
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Resolution",
                            chip_group(
                                std::iter::once((None, "Inherit"))
                                    .chain(
                                        ReplayResolution::ALL
                                            .into_iter()
                                            .map(|r| (Some(r), r.label())),
                                    )
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_res.clone();
                                        chip_button(("g-res", i), label, ov.resolution == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.resolution = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Codec",
                            chip_group(
                                std::iter::once((None, "Inherit"))
                                    .chain(
                                        ReplayCodec::ALL
                                            .into_iter()
                                            .map(|c| (Some(c), c.label())),
                                    )
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_codec.clone();
                                        chip_button(("g-codec", i), label, ov.codec == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.codec = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Quality",
                            chip_group(
                                std::iter::once((None, "Inherit"))
                                    .chain(
                                        ReplayQuality::ALL
                                            .into_iter()
                                            .map(|q| (Some(q), q.label())),
                                    )
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_qual.clone();
                                        chip_button(("g-qual", i), label, ov.quality == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.quality = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Buffer storage",
                            chip_group(
                                std::iter::once((None, "Inherit"))
                                    .chain(
                                        ReplayStorage::ALL
                                            .into_iter()
                                            .map(|s| (Some(s), s.label())),
                                    )
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_stor.clone();
                                        chip_button(("g-stor", i), label, ov.storage == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.storage = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Audio",
                            chip_group(
                                std::iter::once((None, "Inherit"))
                                    .chain(
                                        ReplayAudio::ALL
                                            .into_iter()
                                            .map(|a| (Some(a), a.label())),
                                    )
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_audio.clone();
                                        chip_button(("g-audio", i), label, ov.audio == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.audio = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        ))
                        .child(section_row(
                            "Microphone",
                            chip_group(
                                [(None, "Inherit"), (Some(true), "On"), (Some(false), "Off")]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, (val, label))| {
                                        let k = k_mic.clone();
                                        chip_button(("g-mic", i), label, ov.microphone == val)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.update_game_replay_override(
                                                    k.clone(),
                                                    |o| o.microphone = val,
                                                    cx,
                                                );
                                            }))
                                    }),
                            ),
                        )),
                )
                .when(!notes.is_empty(), |d| {
                    d.child(
                        div()
                            .pt(rems(0.45))
                            .border_t_1()
                            .border_color(rgba(0xffffff16))
                            .flex()
                            .flex_col()
                            .gap(rems(0.35))
                            .child(
                                div()
                                    .text_size(rems(0.95))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xb4c0ba))
                                    .child("Saved notes"),
                            )
                            .children(notes.into_iter().take(5).enumerate().map(|(i, note)| {
                                let note_id = note.id.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.5))
                                    .rounded(rems(0.75))
                                    .bg(rgba(0xffffff0d))
                                    .px(rems(0.75))
                                    .py(rems(0.4))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(rems(0.95))
                                            .child(note.text),
                                    )
                                    .child(
                                        chip_button(("del-note", i), "Remove", false).on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                let _ = this.backend.delete_game_note(&note_id);
                                                cx.notify();
                                            }),
                                        ),
                                    )
                            })),
                    )
                })
                .when(!ov.is_empty(), |d| {
                    d.child(
                        div().flex().justify_end().child(
                            chip_button("reset-game-replay-ov", "Reset all overrides", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_game_replay_override(
                                        k_reset.clone(),
                                        |o| *o = GameReplayOverride::default(),
                                        cx,
                                    );
                                })),
                        ),
                    )
                })
        })
    }
}
