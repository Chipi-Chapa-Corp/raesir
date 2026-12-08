use crate::{
    Launcher,
    backend::Backend,
    header::pill,
    icons::icon,
    replay_ui::chip_button,
    views::switch_pill,
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    model::LibraryGame,
    overlay::{
        audio::{self, AudioState},
        config::OverlayEdge,
        controller::{ConnectedController, InputWatcher, read_batteries},
        linux_tools::{FPS_LIMIT_PRESETS, MangoHudOverride, set_live_fps_limit, set_mangohud_override},
        media::{self, MediaCommand, MediaPlayer},
        state::{
            GamepadButton, InputOptions, OverlayEvent, OverlayToast, ToastKind, ToastQueue,
            diff_unlocked_achievements,
        },
    },
    player_stats::PlayerStats,
    replay::backend::{ActiveSession, ReplayStatus},
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const CAPSULE_WIDTH: f32 = 368.;
const CAPSULE_HEIGHT: f32 = 640.;
const TOAST_WIDTH: f32 = 340.;
const TOAST_HEIGHT: f32 = 240.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayTab {
    Controls,
    Achievements,
}

#[derive(Clone)]
pub(crate) struct OverlayContext {
    pub game: Option<Arc<LibraryGame>>,
    pub pids: Vec<u32>,
    pub stats: Option<Arc<PlayerStats>>,
}

pub(crate) struct OverlayCapsule {
    backend: Arc<Backend>,
    owner: WeakEntity<Launcher>,
    context: OverlayContext,
    tab: OverlayTab,
    audio: Option<AudioState>,
    media: Option<MediaPlayer>,
    controllers: Vec<ConnectedController>,
    fps_limit_index: usize,
    mangohud_hidden: bool,
    replay_paused_session: bool,
    note_input: Entity<EditableTextState>,
    scroll: ScrollHandle,
    _poll_task: Task<()>,
}

impl OverlayCapsule {
    fn new(
        backend: Arc<Backend>,
        owner: WeakEntity<Launcher>,
        context: OverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_rem_size(px(14.));
        let note_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let poll_backend = backend.clone();
        let pids = context.pids.clone();
        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                let p = pids.clone();
                let (audio_state, media_player, pads) = cx
                    .background_executor()
                    .spawn(async move {
                        (audio::read(&p), media::active_player(), read_batteries())
                    })
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        this.audio = audio_state;
                        this.media = media_player;
                        this.controllers = pads;
                        let _ = &poll_backend;
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        });
        Self {
            backend,
            owner,
            context,
            tab: OverlayTab::Controls,
            audio: None,
            media: None,
            controllers: Vec::new(),
            fps_limit_index: 0,
            mangohud_hidden: false,
            replay_paused_session: false,
            note_input,
            scroll: ScrollHandle::new(),
            _poll_task: poll_task,
        }
    }

    fn game_key_title(&self) -> (String, String) {
        match &self.context.game {
            Some(game) => (game.key.clone(), game.title.clone()),
            None => ("global:desktop".into(), "Desktop".into()),
        }
    }

    fn save_note(&mut self, cx: &mut Context<Self>) {
        let text = self.note_input.read(cx).as_str().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let (key, _) = self.game_key_title();
        let backend = self.backend.clone();
        let owner = self.owner.clone();
        self.note_input.update(cx, |state, cx| state.emplace("", cx));
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.add_game_note(&key, &text) })
                .await;
            owner
                .update(cx, |launcher, cx| match res {
                    Ok(note) => {
                        launcher.push_overlay_toast(
                            ToastKind::NoteSaved,
                            "Note saved",
                            Some(note.text),
                            cx,
                        );
                    }
                    Err(error) => {
                        launcher.push_overlay_toast(
                            ToastKind::Error,
                            "Could not save note",
                            Some(error),
                            cx,
                        );
                    }
                })
                .ok();
        })
        .detach();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let (_, title) = self.game_key_title();
        let status = self.backend.replay_status();
        let recording = matches!(status, ReplayStatus::Recording { .. });
        let battery = self
            .controllers
            .iter()
            .find_map(|c| c.battery);

        pill()
            .w_full()
            .rounded(rems(1.35))
            .px(rems(0.95))
            .py(rems(0.65))
            .border_1()
            .border_color(rgba(0xffffff1a))
            .justify_between()
            .gap(rems(0.6))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .size(rems(0.55))
                            .flex_none()
                            .rounded_full()
                            .bg(if recording {
                                rgb(0x9ff4bc)
                            } else {
                                rgb(0x6e8077)
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(0.98))
                            .child(title),
                    ),
            )
            .when_some(battery, |d, bat| {
                let label = if bat.charging {
                    format!("{}%⚡", bat.percent)
                } else {
                    format!("{}%", bat.percent)
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.3))
                        .rounded_full()
                        .bg(rgba(0xffffff14))
                        .px(rems(0.6))
                        .py(rems(0.22))
                        .text_size(rems(0.8))
                        .text_color(if bat.percent <= 20 && !bat.charging {
                            rgb(0xffa7a7)
                        } else {
                            rgb(0xdcece4)
                        })
                        .child(icon("gamepad").size(rems(0.9)))
                        .child(label),
                )
            })
            .child(
                crate::header::button("overlay-close-btn", "close", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.owner
                            .update(cx, |launcher, cx| launcher.close_overlay_window(cx))
                            .ok();
                    },
                )),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> Div {
        let ach_label = self
            .context
            .stats
            .as_ref()
            .map(|s| {
                let unlocked = s
                    .unlocked_count
                    .unwrap_or_else(|| s.achievements.iter().filter(|a| a.unlocked).count());
                let total = s.total.unwrap_or(s.achievements.len());
                format!("Achievements {unlocked}/{total}")
            })
            .unwrap_or_else(|| "Achievements".into());

        pill()
            .w_full()
            .rounded(rems(1.2))
            .p(rems(0.28))
            .border_1()
            .border_color(rgba(0xffffff16))
            .gap(rems(0.3))
            .child(
                chip_button("ov-tab-controls", "Controls", self.tab == OverlayTab::Controls)
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = OverlayTab::Controls;
                        cx.notify();
                    })),
            )
            .child(
                chip_button(
                    "ov-tab-achievements",
                    ach_label,
                    self.tab == OverlayTab::Achievements,
                )
                .flex_1()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tab = OverlayTab::Achievements;
                    cx.notify();
                })),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> Div {
        let cfg = self.backend.overlay_config();
        let replay_status = self.backend.replay_status();
        let replay_hint = cfg.replay_chord_label();
        let owner_replay = self.owner.clone();
        let owner_shot = self.owner.clone();

        let actions_card = pill()
            .w_full()
            .rounded(rems(1.3))
            .p(rems(0.85))
            .border_1()
            .border_color(rgba(0xffffff16))
            .flex_col()
            .items_stretch()
            .gap(rems(0.6))
            .child(
                div()
                    .flex()
                    .gap(rems(0.45))
                    .child(
                        chip_button(
                            "ov-save-replay",
                            format!("Save replay ({replay_hint})"),
                            matches!(replay_status, ReplayStatus::Recording { .. }),
                        )
                        .flex_1()
                        .on_click(move |_, _, cx| {
                            owner_replay
                                .update(cx, |launcher, cx| launcher.trigger_save_replay(cx))
                                .ok();
                        }),
                    )
                    .child(
                        chip_button("ov-screenshot", "Screenshot", false).on_click(
                            move |_, _, cx| {
                                owner_shot
                                    .update(cx, |launcher, cx| launcher.trigger_screenshot(cx))
                                    .ok();
                            },
                        ),
                    ),
            )
            .when(
                matches!(
                    replay_status,
                    ReplayStatus::Recording { .. } | ReplayStatus::OffForSession
                ),
                |d| {
                    let paused = self.replay_paused_session;
                    d.child(
                        div()
                            .id("ov-session-replay-toggle")
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(rems(0.88))
                            .text_color(rgb(0xc8dad0))
                            .cursor_pointer()
                            .child("Buffer active this session")
                            .child(switch_pill(!paused))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.replay_paused_session = !this.replay_paused_session;
                                let paused = this.replay_paused_session;
                                let backend = this.backend.clone();
                                cx.background_executor()
                                    .spawn(async move {
                                        backend.set_replay_disabled_for_session(paused);
                                    })
                                    .detach();
                                cx.notify();
                            })),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.45))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded_full()
                            .bg(rgba(0xffffff12))
                            .px(rems(0.75))
                            .py(rems(0.35))
                            .child(
                                text_input("ov-note-input")
                                    .state(self.note_input.downgrade())
                                    .placeholder("Quick note for this game…")
                                    .placeholder_color(rgb(0x9fb3a8))
                                    .caret_color(rgb_to_hsla(rgb(0xf0f8f3)))
                                    .text_size(rems(0.88)),
                            ),
                    )
                    .child(chip_button("ov-save-note", "Note", false).on_click(
                        cx.listener(|this, _, _, cx| this.save_note(cx)),
                    )),
            );

        let audio_card = self.render_audio_card(cx);
        let media_card = self.render_media_card(cx);

        let mut stack = div()
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .child(actions_card)
            .child(audio_card)
            .when_some(media_card, |d, card| d.child(card));

        #[cfg(target_os = "linux")]
        {
            stack = stack.child(self.render_linux_perf_card(cx));
        }

        stack
    }

    fn render_audio_card(&self, cx: &mut Context<Self>) -> Div {
        let audio = self.audio.clone().unwrap_or_default();
        let vol = audio.volume;
        let muted = audio.muted;
        let mic_muted = audio.mic_muted.unwrap_or(false);

        pill()
            .w_full()
            .rounded(rems(1.3))
            .p(rems(0.85))
            .border_1()
            .border_color(rgba(0xffffff16))
            .flex_col()
            .items_stretch()
            .gap(rems(0.55))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.45))
                            .child(
                                chip_button("ov-master-mute", "", muted)
                                    .px(rems(0.5))
                                    .child(
                                        icon(if muted { "muted" } else { "volume" })
                                            .size(rems(1.)),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = !muted;
                                        if let Some(a) = &mut this.audio {
                                            a.muted = next;
                                        }
                                        cx.background_executor()
                                            .spawn(async move { audio::set_master_muted(next) })
                                            .detach();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.9))
                                    .text_color(rgb(0xe8f2ec))
                                    .child(format!("Master {vol}%")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(rems(0.3))
                            .child(chip_button("ov-vol-down", "−", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let next = vol.saturating_sub(5);
                                    if let Some(a) = &mut this.audio {
                                        a.volume = next;
                                        a.muted = false;
                                    }
                                    cx.background_executor()
                                        .spawn(async move { audio::set_master_volume(next) })
                                        .detach();
                                    cx.notify();
                                },
                            )))
                            .child(chip_button("ov-vol-up", "+", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let next = (vol + 5).min(150);
                                    if let Some(a) = &mut this.audio {
                                        a.volume = next;
                                        a.muted = false;
                                    }
                                    cx.background_executor()
                                        .spawn(async move { audio::set_master_volume(next) })
                                        .detach();
                                    cx.notify();
                                },
                            )))
                            .child(
                                chip_button(
                                    "ov-mic-mute",
                                    if mic_muted { "Mic muted" } else { "Mic on" },
                                    mic_muted,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = !mic_muted;
                                    if let Some(a) = &mut this.audio {
                                        a.mic_muted = Some(next);
                                    }
                                    cx.background_executor()
                                        .spawn(async move { audio::set_mic_muted(next) })
                                        .detach();
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .children(audio.apps.into_iter().take(4).enumerate().map(|(i, app)| {
                let streams_dn = app.streams.clone();
                let streams_up = app.streams.clone();
                let streams_mute = app.streams.clone();
                let app_vol = app.volume;
                let app_muted = app.muted;
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.45))
                    .pt(rems(0.25))
                    .border_t_1()
                    .border_color(rgba(0xffffff10))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(rems(0.84))
                            .text_color(if app.is_game {
                                rgb(0x9ff4bc)
                            } else {
                                rgb(0xc3d5cb)
                            })
                            .child(format!("{} · {}%", app.name, app_vol)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(rems(0.25))
                            .child(
                                chip_button(("ov-app-mute", i), if app_muted { "Unmute" } else { "Mute" }, app_muted)
                                    .px(rems(0.55))
                                    .py(rems(0.2))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        let s = streams_mute.clone();
                                        let next = !app_muted;
                                        cx.background_executor()
                                            .spawn(async move { audio::set_streams_muted(&s, next) })
                                            .detach();
                                    })),
                            )
                            .child(
                                chip_button(("ov-app-dn", i), "−", false)
                                    .px(rems(0.55))
                                    .py(rems(0.2))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        let s = streams_dn.clone();
                                        let next = app_vol.saturating_sub(10);
                                        cx.background_executor()
                                            .spawn(async move {
                                                audio::set_streams_volume(&s, next);
                                            })
                                            .detach();
                                    })),
                            )
                            .child(
                                chip_button(("ov-app-up", i), "+", false)
                                    .px(rems(0.55))
                                    .py(rems(0.2))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        let s = streams_up.clone();
                                        let next = (app_vol + 10).min(150);
                                        cx.background_executor()
                                            .spawn(async move {
                                                audio::set_streams_volume(&s, next);
                                            })
                                            .detach();
                                    })),
                            ),
                    )
            }))
    }

    fn render_media_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let player = self.media.as_ref()?;
        let id_prev = player.id.clone();
        let id_play = player.id.clone();
        let id_next = player.id.clone();
        let title = if player.title.is_empty() {
            player.identity.clone()
        } else {
            player.title.clone()
        };
        Some(
            pill()
                .w_full()
                .rounded(rems(1.3))
                .px(rems(0.85))
                .py(rems(0.65))
                .border_1()
                .border_color(rgba(0xffffff16))
                .justify_between()
                .gap(rems(0.6))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(rems(0.1))
                        .child(
                            div()
                                .truncate()
                                .text_size(rems(0.88))
                                .font_weight(FontWeight::MEDIUM)
                                .child(title),
                        )
                        .when(!player.artist.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(rems(0.78))
                                    .text_color(rgb(0x9fb3a8))
                                    .child(player.artist.clone()),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.25))
                        .child(
                            chip_button("ov-media-prev", "", false)
                                .px(rems(0.45))
                                .child(icon("rewind").size(rems(0.95)))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let id = id_prev.clone();
                                    cx.background_executor()
                                        .spawn(async move {
                                            let _ = media::send_command(&id, MediaCommand::Previous);
                                        })
                                        .detach();
                                })),
                        )
                        .child(
                            chip_button("ov-media-play", "", true)
                                .px(rems(0.55))
                                .child(
                                    icon(if player.playing { "pause" } else { "play" })
                                        .size(rems(0.95))
                                        .text_color(rgb(0x101010)),
                                )
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let id = id_play.clone();
                                    cx.background_executor()
                                        .spawn(async move {
                                            let _ =
                                                media::send_command(&id, MediaCommand::PlayPause);
                                        })
                                        .detach();
                                })),
                        )
                        .child(
                            chip_button("ov-media-next", "", false)
                                .px(rems(0.45))
                                .child(icon("forward").size(rems(0.95)))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let id = id_next.clone();
                                    cx.background_executor()
                                        .spawn(async move {
                                            let _ = media::send_command(&id, MediaCommand::Next);
                                        })
                                        .detach();
                                })),
                        ),
                ),
        )
    }

    #[cfg(target_os = "linux")]
    fn render_linux_perf_card(&self, cx: &mut Context<Self>) -> Div {
        let current_fps = FPS_LIMIT_PRESETS[self.fps_limit_index];
        let fps_label = if current_fps == 0 {
            "Uncapped".into()
        } else {
            format!("{current_fps} FPS")
        };
        let pids_dn = self.context.pids.clone();
        let pids_up = self.context.pids.clone();
        let hidden = self.mangohud_hidden;

        pill()
            .w_full()
            .rounded(rems(1.3))
            .p(rems(0.85))
            .border_1()
            .border_color(rgba(0xffffff16))
            .flex_col()
            .items_stretch()
            .gap(rems(0.55))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .text_size(rems(0.88))
                            .text_color(rgb(0xd8e6de))
                            .child("FPS limit"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.3))
                            .child(chip_button("ov-fps-dn", "−", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if this.fps_limit_index > 0 {
                                        this.fps_limit_index -= 1;
                                        let limit = FPS_LIMIT_PRESETS[this.fps_limit_index];
                                        let p = pids_dn.clone();
                                        let h = this.mangohud_hidden;
                                        cx.background_executor()
                                            .spawn(async move {
                                                let _ = set_live_fps_limit(&p, limit, h);
                                            })
                                            .detach();
                                        cx.notify();
                                    }
                                },
                            )))
                            .child(
                                chip_button("ov-fps-val", fps_label, current_fps > 0)
                                    .min_w(rems(5.6)),
                            )
                            .child(chip_button("ov-fps-up", "+", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if this.fps_limit_index + 1 < FPS_LIMIT_PRESETS.len() {
                                        this.fps_limit_index += 1;
                                        let limit = FPS_LIMIT_PRESETS[this.fps_limit_index];
                                        let p = pids_up.clone();
                                        let h = this.mangohud_hidden;
                                        cx.background_executor()
                                            .spawn(async move {
                                                let _ = set_live_fps_limit(&p, limit, h);
                                            })
                                            .detach();
                                        cx.notify();
                                    }
                                },
                            ))),
                    ),
            )
            .child(
                div()
                    .id("ov-mangohud-toggle")
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(rems(0.88))
                    .text_color(rgb(0xd8e6de))
                    .cursor_pointer()
                    .child("Show MangoHud")
                    .child(switch_pill(!hidden))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mangohud_hidden = !this.mangohud_hidden;
                        let hidden = this.mangohud_hidden;
                        let limit = FPS_LIMIT_PRESETS[this.fps_limit_index];
                        cx.background_executor()
                            .spawn(async move {
                                let _ = set_mangohud_override(Some(&MangoHudOverride {
                                    hidden,
                                    fps_limit: (limit > 0).then_some(limit),
                                }));
                            })
                            .detach();
                        cx.notify();
                    })),
            )
    }

    fn render_achievements(&self) -> Div {
        let Some(stats) = &self.context.stats else {
            return pill()
                .w_full()
                .rounded(rems(1.3))
                .p(rems(1.1))
                .border_1()
                .border_color(rgba(0xffffff16))
                .justify_center()
                .text_size(rems(0.9))
                .text_color(rgb(0x9fb3a8))
                .child("No achievements loaded for this game.");
        };

        let indices = stats.highlights();
        pill()
            .w_full()
            .rounded(rems(1.3))
            .p(rems(0.75))
            .border_1()
            .border_color(rgba(0xffffff16))
            .flex_col()
            .items_stretch()
            .gap(rems(0.45))
            .children(indices.into_iter().take(40).map(|idx| {
                let ach = &stats.achievements[idx];
                let pct = (ach.completion() * 100.).round() as u32;
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.55))
                    .rounded(rems(0.85))
                    .bg(if ach.unlocked {
                        rgba(0x9ff4bc1a)
                    } else {
                        rgba(0xffffff0b)
                    })
                    .px(rems(0.7))
                    .py(rems(0.48))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.1))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(0.88))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if ach.unlocked {
                                        rgb(0xeaf8ef)
                                    } else {
                                        rgb(0xc6d4cc)
                                    })
                                    .child(ach.name.clone()),
                            )
                            .when_some(ach.description_text(), |d, desc| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(rems(0.76))
                                        .text_color(rgb(0x92a69c))
                                        .child(desc.to_owned()),
                                )
                            }),
                    )
                    .child(if ach.unlocked {
                        icon("check")
                            .size(rems(1.))
                            .text_color(rgb(0x9ff4bc))
                            .into_any_element()
                    } else {
                        div()
                            .text_size(rems(0.78))
                            .text_color(rgb(0x95a89e))
                            .child(format!("{pct}%"))
                            .into_any_element()
                    })
            }))
    }
}

impl Render for OverlayCapsule {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgba(0x00000000))
            .p(rems(0.5))
            .flex()
            .flex_col()
            .gap(rems(0.55))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.owner
                        .update(cx, |launcher, cx| launcher.close_overlay_window(cx))
                        .ok();
                }
            }))
            .child(self.render_header(cx))
            .child(self.render_tabs(cx))
            .child(
                div()
                    .id("overlay-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(match self.tab {
                        OverlayTab::Controls => self.render_controls(cx),
                        OverlayTab::Achievements => self.render_achievements(),
                    }),
            )
    }
}

pub(crate) struct OverlayToastView {
    queue: Arc<Mutex<ToastQueue>>,
    _ticker: Task<()>,
}

impl OverlayToastView {
    fn new(
        queue: Arc<Mutex<ToastQueue>>,
        owner: WeakEntity<Launcher>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_rem_size(px(14.));
        let tick_queue = queue.clone();
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let (changed, empty) = {
                    let mut q = tick_queue.lock().unwrap_or_else(|e| e.into_inner());
                    let changed = q.prune(Instant::now());
                    (changed, q.is_empty())
                };
                if empty {
                    owner
                        .update(cx, |launcher, cx| launcher.close_toast_window(cx))
                        .ok();
                    break;
                }
                if changed && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            queue,
            _ticker: ticker,
        }
    }
}

impl Render for OverlayToastView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<OverlayToast> = self
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .visible();
        div()
            .size_full()
            .bg(rgba(0x00000000))
            .p(rems(0.45))
            .flex()
            .flex_col()
            .items_end()
            .gap(rems(0.45))
            .children(items.into_iter().map(|toast| {
                let accent = match toast.kind {
                    ToastKind::AchievementUnlocked => rgb(0x9ff4bc),
                    ToastKind::ReplaySaved => rgb(0x9bd7ff),
                    ToastKind::ScreenshotSaved | ToastKind::NoteSaved => rgb(0xdcece4),
                    ToastKind::Error => rgb(0xff9b9b),
                };
                let icon_name = match toast.kind {
                    ToastKind::AchievementUnlocked => "star",
                    ToastKind::ReplaySaved => "play",
                    ToastKind::ScreenshotSaved => "eye",
                    ToastKind::NoteSaved => "edit",
                    ToastKind::Error => "warning",
                };
                pill()
                    .w_full()
                    .rounded(rems(1.25))
                    .px(rems(0.95))
                    .py(rems(0.65))
                    .border_1()
                    .border_color(rgba(0xffffff1f))
                    .gap(rems(0.65))
                    .child(
                        div()
                            .size(rems(2.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgba(0xffffff14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(icon_name).size(rems(1.05)).text_color(accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.08))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(rems(0.92))
                                    .child(toast.title),
                            )
                            .when_some(toast.subtitle, |d, sub| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(rems(0.8))
                                        .text_color(rgb(0xaabdb4))
                                        .child(sub),
                                )
                            }),
                    )
            }))
    }
}

pub(crate) struct OverlayRuntime {
    pub capsule_window: Option<AnyWindowHandle>,
    pub toast_window: Option<AnyWindowHandle>,
    pub toasts: Arc<Mutex<ToastQueue>>,
    pub watcher: Option<InputWatcher>,
    pub watcher_task: Option<Task<()>>,
    pub achievement_task: Option<Task<()>>,
    pub last_stats: Option<(String, Arc<PlayerStats>)>,
}

impl Default for OverlayRuntime {
    fn default() -> Self {
        Self {
            capsule_window: None,
            toast_window: None,
            toasts: Arc::new(Mutex::new(ToastQueue::default())),
            watcher: None,
            watcher_task: None,
            achievement_task: None,
            last_stats: None,
        }
    }
}

fn open_overlay_surface<V: Render + 'static>(
    cx: &mut App,
    width: f32,
    height: f32,
    edge: OverlayEdge,
    interactive: bool,
    namespace: &'static str,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
) -> Result<WindowHandle<V>, String> {
    let mut build = Some(build);
    let bounds = Bounds {
        origin: point(px(24.), px(24.)),
        size: size(px(width), px(height)),
    };

    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let anchor = if !interactive {
            Anchor::TOP | Anchor::RIGHT
        } else {
            match edge {
                OverlayEdge::Right => Anchor::RIGHT,
                OverlayEdge::Left => Anchor::LEFT,
            }
        };
        let ls_opts = LayerShellOptions::default()
            .namespace(namespace)
            .layer(Layer::Overlay)
            .anchor(anchor)
            .margin((px(16.), px(16.), px(16.), px(16.)))
            .keyboard_interactivity(if interactive {
                KeyboardInteractivity::OnDemand
            } else {
                KeyboardInteractivity::None
            });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: interactive,
            show: true,
            kind: WindowKind::LayerShell(ls_opts),
            is_movable: false,
            is_resizable: false,
            linux_window_background: LinuxWindowBackground::Transparent,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some(namespace.into()),
            ..Default::default()
        };
        if let Ok(handle) = cx.open_window(options, |window, cx| {
            let f = build.take().expect("overlay builder");
            cx.new(|cx| f(window, cx))
        }) {
            return Ok(handle);
        }
    }

    #[cfg(not(target_os = "linux"))]
    let _ = (edge, namespace);

    let fallback = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: interactive,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: interactive,
        is_resizable: false,
        #[cfg(target_os = "linux")]
        linux_window_background: LinuxWindowBackground::Transparent,
        #[cfg(target_os = "windows")]
        windows_window_background: WindowsWindowBackground::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    cx.open_window(fallback, |window, cx| {
        #[cfg(windows)]
        configure_windows_overlay_window(window, interactive);
        let f = build.take().expect("overlay builder");
        cx.new(|cx| f(window, cx))
    })
    .map_err(|e| e.to_string())
}

#[cfg(windows)]
fn configure_windows_overlay_window(window: &Window, interactive: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    };
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as *mut core::ffi::c_void;
    unsafe {
        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        ex |= WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        if !interactive {
            ex |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

impl Launcher {
    pub(crate) fn active_running_game(&self) -> Option<(Arc<LibraryGame>, Vec<u32>)> {
        self.game_activity.values().find_map(|session| {
            if let crate::game_activity::Activity::Running(pids) = &session.activity {
                Some((
                    session.game.clone(),
                    pids.iter().map(|p| p.pid()).collect(),
                ))
            } else {
                None
            }
        })
    }

    pub(crate) fn sync_replay_runtime(&mut self, cx: &mut Context<Self>) {
        let active = self.active_running_game().map(|(game, pids)| ActiveSession {
            game_key: game.key.clone(),
            game_title: game.title.clone(),
            pids,
        });
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move {
                backend.sync_replay_for_game(active);
            })
            .detach();
    }

    pub(crate) fn sync_overlay_watcher(&mut self, cx: &mut Context<Self>) {
        let cfg = self.backend.overlay_config();
        if !cfg.enabled {
            self.overlay.watcher = None;
            self.overlay.watcher_task = None;
            self.overlay.achievement_task = None;
            self.close_overlay_window(cx);
            return;
        }

        let input_opts = InputOptions {
            replay_button: GamepadButton::from(cfg.replay_chord_button),
            screenshot_button: GamepadButton::from(cfg.screenshot_chord_button),
            use_back_start_chord: cfg!(windows) && cfg.gamepad_chord_enabled,
        };

        if let Some(watcher) = &self.overlay.watcher {
            watcher.set_options(input_opts);
        } else if cfg.gamepad_chord_enabled {
            let (tx, rx) = std::sync::mpsc::channel::<OverlayEvent>();
            if let Ok(watcher) = InputWatcher::start(input_opts, move |ev| {
                let _ = tx.send(ev);
            }) {
                self.overlay.watcher = Some(watcher);
                self.overlay.watcher_task = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(60))
                            .await;
                        let mut events = Vec::new();
                        while let Ok(ev) = rx.try_recv() {
                            events.push(ev);
                        }
                        if events.is_empty() {
                            continue;
                        }
                        let ok = this
                            .update(cx, |this, cx| {
                                for ev in events {
                                    match ev {
                                        OverlayEvent::Open => this.open_overlay_window(cx),
                                        OverlayEvent::Close => this.close_overlay_window(cx),
                                        OverlayEvent::SaveReplay => this.trigger_save_replay(cx),
                                        OverlayEvent::Screenshot => this.trigger_screenshot(cx),
                                        OverlayEvent::VolumeStep(delta) => {
                                            cx.background_executor()
                                                .spawn(async move {
                                                    audio::step_master_volume(delta);
                                                })
                                                .detach();
                                        }
                                        OverlayEvent::Navigate(_) => {}
                                    }
                                }
                            })
                            .is_ok();
                        if !ok {
                            break;
                        }
                    }
                }));
            }
        }

        if self.overlay.achievement_task.is_none() && cfg.show_toasts {
            let backend = self.backend.clone();
            self.overlay.achievement_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(15))
                        .await;
                    let Ok(active_game) =
                        this.update(cx, |this, _| this.active_running_game().map(|(g, _)| g))
                    else {
                        break;
                    };
                    let Some(game) = active_game else {
                        continue;
                    };
                    let b = backend.clone();
                    let g = game.clone();
                    let stats = cx
                        .background_executor()
                        .spawn(async move { b.player_stats(&g, false) })
                        .await;
                    if !stats.has_data() {
                        continue;
                    }
                    let stats = Arc::new(stats);
                    let _ = this.update(cx, |this, cx| {
                        let newly = match &this.overlay.last_stats {
                            Some((prev_key, prev)) if prev_key == &game.key => {
                                diff_unlocked_achievements(Some(prev), &stats)
                                    .into_iter()
                                    .map(|a| (a.name.clone(), a.description_text().map(str::to_owned)))
                                    .collect::<Vec<_>>()
                            }
                            _ => Vec::new(),
                        };
                        this.overlay.last_stats = Some((game.key.clone(), stats));
                        for (name, desc) in newly {
                            this.push_overlay_toast(
                                ToastKind::AchievementUnlocked,
                                format!("Achievement: {name}"),
                                desc,
                                cx,
                            );
                        }
                    });
                }
            }));
        }
    }

    pub(crate) fn toggle_overlay_window(&mut self, cx: &mut Context<Self>) {
        if self.overlay.capsule_window.is_some() {
            self.close_overlay_window(cx);
        } else {
            self.open_overlay_window(cx);
        }
    }

    pub(crate) fn open_overlay_window(&mut self, cx: &mut Context<Self>) {
        if self.overlay.capsule_window.is_some() {
            return;
        }
        let cfg = self.backend.overlay_config();
        let (game, pids) = match self.active_running_game() {
            Some((g, p)) => (Some(g), p),
            None => (
                self.details
                    .as_ref()
                    .map(|d| Arc::new(d.read(cx).game().clone())),
                Vec::new(),
            ),
        };
        let stats = game.as_ref().and_then(|g| self.backend.remembered_stats(g));
        let context = OverlayContext { game, pids, stats };
        let backend = self.backend.clone();
        let owner = cx.weak_entity();
        self.backend.set_replay_overlay_open(true);
        if let Some(watcher) = &self.overlay.watcher {
            watcher.notify_open();
        }
        match open_overlay_surface(
            cx,
            CAPSULE_WIDTH,
            CAPSULE_HEIGHT,
            cfg.edge,
            true,
            "raesir-overlay",
            move |window, cx| OverlayCapsule::new(backend, owner, context, window, cx),
        ) {
            Ok(handle) => {
                self.overlay.capsule_window = Some(handle.into());
            }
            Err(error) => {
                self.backend.set_replay_overlay_open(false);
                self.notice(format!("Could not open overlay: {error}"), cx);
            }
        }
    }

    pub(crate) fn close_overlay_window(&mut self, cx: &mut Context<Self>) {
        self.backend.set_replay_overlay_open(false);
        if let Some(watcher) = &self.overlay.watcher {
            watcher.notify_close();
        }
        if let Some(handle) = self.overlay.capsule_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(crate) fn close_toast_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.overlay.toast_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(crate) fn push_overlay_toast(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        subtitle: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.backend.overlay_config();
        let title = title.into();
        if !cfg.show_toasts {
            self.notice(title, cx);
            return;
        }
        self.overlay
            .toasts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(kind, title, subtitle, Instant::now());
        if let Some(handle) = self.overlay.toast_window {
            let _ = handle.update(cx, |_, _, cx| cx.refresh_windows());
            return;
        }
        let queue = self.overlay.toasts.clone();
        let owner = cx.weak_entity();
        if let Ok(handle) = open_overlay_surface(
            cx,
            TOAST_WIDTH,
            TOAST_HEIGHT,
            OverlayEdge::Right,
            false,
            "raesir-overlay-toast",
            move |window, cx| OverlayToastView::new(queue, owner, window, cx),
        ) {
            self.overlay.toast_window = Some(handle.into());
        }
    }

    pub(crate) fn trigger_save_replay(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let active_game = self.active_running_game().map(|(g, _)| g);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.save_instant_replay() })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(saved) => {
                    if let Some(game) = active_game {
                        this.backend.invalidate_details_memory(&game);
                    }
                    if let Some(details) = &this.details {
                        details.update(cx, |page, cx| page.refresh_local_media(cx));
                    }
                    let subtitle = format!(
                        "{}s{}",
                        saved.capture.duration_secs.unwrap_or(30),
                        if saved.capture.lossless {
                            " · Lossless"
                        } else {
                            ""
                        }
                    );
                    this.push_overlay_toast(
                        ToastKind::ReplaySaved,
                        "Replay saved",
                        Some(subtitle),
                        cx,
                    );
                }
                Err(error) => {
                    this.push_overlay_toast(
                        ToastKind::Error,
                        "Replay save failed",
                        Some(error),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn trigger_screenshot(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let active = self.active_running_game().map(|(g, _)| g);
        let (key, title) = match &active {
            Some(g) => (g.key.clone(), g.title.clone()),
            None => self
                .details
                .as_ref()
                .map(|d| {
                    let g = d.read(cx).game();
                    (g.key.clone(), g.title.clone())
                })
                .unwrap_or_else(|| ("global:desktop".into(), "Desktop".into())),
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.take_game_screenshot(&key, &title) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(capture) => {
                    if let Some(game) = active {
                        this.backend.invalidate_details_memory(&game);
                    }
                    if let Some(details) = &this.details {
                        details.update(cx, |page, cx| page.refresh_local_media(cx));
                    }
                    this.push_overlay_toast(
                        ToastKind::ScreenshotSaved,
                        "Screenshot saved",
                        capture
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(str::to_owned),
                        cx,
                    );
                }
                Err(error) => {
                    this.push_overlay_toast(
                        ToastKind::Error,
                        "Screenshot failed",
                        Some(error),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn matches_hotkey(hotkey: &str, keystroke: &Keystroke) -> bool {
        let mut need_ctrl = false;
        let mut need_shift = false;
        let mut need_alt = false;
        let mut target_key = "";
        for part in hotkey.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => need_ctrl = true,
                "shift" => need_shift = true,
                "alt" => need_alt = true,
                other if !other.is_empty() => target_key = part,
                _ => {}
            }
        }
        !target_key.is_empty()
            && keystroke.modifiers.control == need_ctrl
            && keystroke.modifiers.shift == need_shift
            && keystroke.modifiers.alt == need_alt
            && keystroke.key.eq_ignore_ascii_case(target_key)
    }
}

#[cfg(test)]
mod tests {
    use super::Launcher;
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn hotkey_matcher_checks_modifiers_and_key_case_insensitively() {
        let ctrl_shift_g = Keystroke {
            modifiers: Modifiers {
                control: true,
                shift: true,
                ..Default::default()
            },
            key: "g".into(),
            key_char: None,
        };
        assert!(Launcher::matches_hotkey("Ctrl+Shift+G", &ctrl_shift_g));
        assert!(!Launcher::matches_hotkey("Alt+G", &ctrl_shift_g));

        let alt_f10 = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
            key: "f10".into(),
            key_char: None,
        };
        assert!(Launcher::matches_hotkey("Alt+F10", &alt_f10));
        assert!(!Launcher::matches_hotkey("F10", &alt_f10));
    }
}
