use crate::{
    Launcher,
    backend::Backend,
    friends_ui::{avatar_badge, format_time, friend_subtitle, status_color},
    header::pill,
    icons::icon,
    theme,
    views::switch_pill,
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
#[cfg(target_os = "linux")]
use raesir_backend::overlay::linux_tools::{
    FPS_LIMIT_PRESETS, MangoHudOverride, set_live_fps_limit, set_mangohud_override,
};
use raesir_backend::{
    model::LibraryGame,
    overlay::{
        audio::{self, AudioState},
        config::OverlayEdge,
        controller::{ConnectedController, InputWatcher, read_batteries},
        media::{self, MediaCommand, MediaPlayer},
        state::{
            GamepadButton, InputOptions, OverlayEvent, OverlayToast, ToastKind, ToastQueue,
            diff_unlocked_achievements,
        },
        system::{self, SystemStatus},
    },
    player_stats::PlayerStats,
    replay::backend::{ActiveSession, ReplayStatus},
    steam::social::SocialSnapshot,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const CAPSULE_WIDTH: f32 = 400.;
const CAPSULE_HEIGHT: f32 = 680.;
const TOAST_WIDTH: f32 = 340.;
const TOAST_HEIGHT: f32 = 240.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayTab {
    Controls,
    Friends,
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
    system: SystemStatus,
    focus_row: usize,
    fps_limit_index: usize,
    mangohud_hidden: bool,
    replay_paused_session: bool,
    note_input: Entity<EditableTextState>,
    chat_input: Entity<EditableTextState>,
    chat_friend: Option<u64>,
    social: SocialSnapshot,
    scroll: ScrollHandle,
    _poll_task: Task<()>,
}

fn chip_button(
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

impl OverlayCapsule {
    fn new(
        backend: Arc<Backend>,
        owner: WeakEntity<Launcher>,
        context: OverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_rem_size(px(16.));
        let note_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let chat_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let initial_social = backend.social_snapshot();
        let poll_backend = backend.clone();
        let pids = context.pids.clone();
        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                let p = pids.clone();
                let sb = poll_backend.clone();
                let (audio_state, media_player, pads, snap, sys) = cx
                    .background_executor()
                    .spawn(async move {
                        (
                            audio::read(&p),
                            media::active_player(),
                            read_batteries(),
                            sb.social_snapshot(),
                            system::read_system_status(),
                        )
                    })
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        this.audio = audio_state;
                        this.media = media_player;
                        this.controllers = pads;
                        this.social = snap;
                        this.system = sys;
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
            system: system::read_system_status(),
            focus_row: 0,
            fps_limit_index: 0,
            mangohud_hidden: false,
            replay_paused_session: false,
            note_input,
            chat_input,
            chat_friend: None,
            social: initial_social,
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
                                rgb(0xf0f8f3)
                            } else {
                                rgb(0x6e8077)
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .when_some(self.system.battery_percent, |d, pct| {
                let label = if self.system.battery_charging {
                    format!("{pct}%⚡")
                } else {
                    format!("{pct}%")
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.25))
                        .rounded_full()
                        .bg(rgba(0xffffff14))
                        .px(rems(0.55))
                        .py(rems(0.22))
                        .text_color(if pct <= 20 && !self.system.battery_charging {
                            rgb(0xffa7a7)
                        } else {
                            rgb(0xdcece4)
                        })
                        .child(label),
                )
            })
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

    fn send_overlay_chat(&mut self, cx: &mut Context<Self>) {
        let Some(fid) = self.chat_friend else {
            return;
        };
        let text = self.chat_input.read(cx).as_str().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.chat_input.update(cx, |s, cx| s.emplace("", cx));
        let backend = self.backend.clone();
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_send_message(fid, &text) })
                .await;
            match res {
                Ok(()) => {
                    this.update(cx, |this, cx| {
                        this.social = this.backend.social_snapshot();
                        cx.notify();
                    })
                    .ok();
                }
                Err(err) => {
                    owner
                        .update(cx, |launcher, cx| {
                            launcher.push_overlay_toast(
                                ToastKind::Error,
                                "Message failed",
                                Some(err),
                                cx,
                            );
                        })
                        .ok();
                }
            }
        })
        .detach();
    }

    fn running_steam_appids(&self) -> Vec<u32> {
        let mut out = Vec::new();
        if let Some(game) = &self.context.game
            && game.store == "steam"
            && let Ok(id) = game.id.parse::<u32>()
        {
            out.push(id);
        }
        if let Some(me) = &self.social.me
            && let Some(game) = &me.in_game
            && game.appid != 0
            && !out.contains(&game.appid)
        {
            out.push(game.appid);
        }
        out
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> Div {
        let ach_label = self
            .context
            .stats
            .as_ref()
            .map(|s| {
                let (unlocked, total) = s.progress();
                format!("Ach {unlocked}/{total}")
            })
            .unwrap_or_else(|| "Achievements".into());
        let attention = self.social.unread_total() + self.social.invites.len() as u32;
        let friends_label = if attention > 0 {
            format!("Friends ({attention})")
        } else if self.social.connected {
            format!("Friends · {}", self.social.online_count())
        } else {
            "Friends".into()
        };

        pill()
            .w_full()
            .rounded(rems(1.2))
            .p(rems(0.28))
            .border_1()
            .border_color(rgba(0xffffff16))
            .gap(rems(0.25))
            .child(
                chip_button("ov-tab-controls", "Controls", self.tab == OverlayTab::Controls)
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = OverlayTab::Controls;
                        cx.notify();
                    })),
            )
            .child(
                chip_button("ov-tab-friends", friends_label, self.tab == OverlayTab::Friends)
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = OverlayTab::Friends;
                        this.social = this.backend.social_snapshot();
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

    fn render_friends(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let snap = &self.social;
        if !snap.connected {
            return pill()
                .w_full()
                .rounded(rems(1.3))
                .p(rems(1.0))
                .border_1()
                .border_color(rgba(0xffffff16))
                .flex_col()
                .items_center()
                .gap(rems(0.5))
                .child(icon("steam").size(rems(1.8)))
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_HI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Steam Friends offline"),
                )
                .child(
                    div()
                        .text_size(rems(1.05))
                        .text_color(rgb(theme::TEXT_DIM))
                        .text_center()
                        .child(
                            snap.error
                                .clone()
                                .unwrap_or_else(|| "Sign in to Steam to chat and join games.".into()),
                        ),
                );
        }

        let can_invite = snap.capabilities.can_invite
            && snap
                .me
                .as_ref()
                .and_then(|m| m.in_game.as_ref())
                .is_some_and(|g| g.is_joinable());

        if let Some(fid) = self.chat_friend
            && let Some(friend) = snap.friends.iter().find(|f| f.steam_id == fid)
        {
            let messages = snap.chats.get(&fid).map(Vec::as_slice).unwrap_or(&[]);
            let joinable = friend.in_game.as_ref().is_some_and(|g| g.is_joinable());
            let input_focus = self.chat_input.focus_handle(cx);
            let input_active = input_focus.is_focused(window);
            let running = self.running_steam_appids();

            return pill()
                .w_full()
                .rounded(rems(1.3))
                .p(rems(0.8))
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
                        .gap(rems(0.45))
                        .child(
                            div()
                                .id("ov-chat-back")
                                .size(rems(1.8))
                                .rounded_full()
                                .bg(rgba(theme::INK_ELEVATED))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon("back").size(rems(0.95)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.chat_friend = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(friend.display_name().to_owned()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(rems(1.0))
                                        .text_color(rgb(theme::TEXT_DIM))
                                        .child(friend_subtitle(friend)),
                                ),
                        )
                        .when(joinable, |d| {
                            let running = running.clone();
                            d.child(
                                div()
                                    .id("ov-chat-join")
                                    .px(rems(0.6))
                                    .py(rems(0.25))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT))
                                    .text_color(rgb(0x16181a))
                                    .text_size(rems(1.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .child("Join")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let backend = this.backend.clone();
                                        let owner = this.owner.clone();
                                        let running = running.clone();
                                        cx.spawn(async move |_, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    backend.social_join_friend(fid, &running)
                                                })
                                                .await;
                                            owner
                                                .update(cx, |launcher, cx| match res {
                                                    Ok(()) => launcher.push_overlay_toast(
                                                        ToastKind::GameInvite,
                                                        "Joining game…",
                                                        None,
                                                        cx,
                                                    ),
                                                    Err(err) => launcher.push_overlay_toast(
                                                        ToastKind::Error,
                                                        "Could not join",
                                                        Some(err),
                                                        cx,
                                                    ),
                                                })
                                                .ok();
                                        })
                                        .detach();
                                    })),
                            )
                        })
                        .when(can_invite && friend.state.is_online(), |d| {
                            d.child(
                                div()
                                    .id("ov-chat-invite")
                                    .px(rems(0.55))
                                    .py(rems(0.25))
                                    .rounded_full()
                                    .bg(rgba(theme::INK_ELEVATED))
                                    .text_size(rems(1.0))
                                    .cursor_pointer()
                                    .child("Invite")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let backend = this.backend.clone();
                                        let owner = this.owner.clone();
                                        cx.spawn(async move |_, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    backend.social_invite_friend(fid)
                                                })
                                                .await;
                                            owner
                                                .update(cx, |launcher, cx| match res {
                                                    Ok(()) => launcher.push_overlay_toast(
                                                        ToastKind::GameInvite,
                                                        "Invite sent",
                                                        None,
                                                        cx,
                                                    ),
                                                    Err(err) => launcher.push_overlay_toast(
                                                        ToastKind::Error,
                                                        "Invite failed",
                                                        Some(err),
                                                        cx,
                                                    ),
                                                })
                                                .ok();
                                        })
                                        .detach();
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.35))
                        .py(rems(0.25))
                        .children(messages.iter().rev().take(16).rev().map(|msg| {
                            let time = format_time(msg.timestamp);
                            div()
                                .w_full()
                                .flex()
                                .when(msg.outgoing, |d| d.justify_end())
                                .child(
                                    div()
                                        .max_w(rems(17.))
                                        .px(rems(0.65))
                                        .py(rems(0.38))
                                        .rounded(rems(0.8))
                                        .bg(if msg.outgoing {
                                            rgba(theme::ACCENT_SOFT)
                                        } else {
                                            rgba(theme::INK_ELEVATED)
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.1))
                                        .child(
                                            div()
                                                .text_size(rems(1.05))
                                                .child(msg.text.clone()),
                                        )
                                        .when(!time.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_size(rems(1.0))
                                                    .text_color(rgb(theme::TEXT_DIM))
                                                    .child(time),
                                            )
                                        }),
                                )
                        })),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.4))
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "enter" && !ev.keystroke.modifiers.shift {
                                this.send_overlay_chat(cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(rems(0.65))
                                .py(rems(0.38))
                                .rounded(rems(0.8))
                                .bg(if input_active {
                                    rgba(0xffffff1f)
                                } else {
                                    rgba(theme::INK_ELEVATED)
                                })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.focus(&input_focus, cx);
                                })
                                .child(
                                    text_input("ov-chat-input")
                                        .state(self.chat_input.downgrade())
                                        .placeholder("Reply…")
                                        .placeholder_color(rgb(theme::TEXT_DIM))
                                        .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                                        .flex_1()
                                        .whitespace_nowrap()
                                        .text_size(rems(1.05))
                                        .text_color(rgb(theme::TEXT_HI)),
                                ),
                        )
                        .child(
                            div()
                                .id("ov-chat-send")
                                .size(rems(2.0))
                                .rounded_full()
                                .bg(rgb(theme::ACCENT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon("send").size(rems(0.9)).text_color(rgb(0x16181a)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.send_overlay_chat(cx);
                                })),
                        ),
                );
        }

        let online_friends: Vec<_> = snap
            .friends
            .iter()
            .filter(|f| f.in_game.is_some() || f.state.is_online() || f.unread_count > 0)
            .collect();
        let running = self.running_steam_appids();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(rems(0.55))
            .when(!snap.invites.is_empty(), |d| {
                d.child(
                    pill()
                        .w_full()
                        .rounded(rems(1.3))
                        .p(rems(0.75))
                        .border_1()
                        .border_color(rgba(theme::HAIRLINE))
                        .flex_col()
                        .items_stretch()
                        .gap(rems(0.45))
                        .children(snap.invites.iter().enumerate().map(|(idx, inv)| {
                            let inv_id = inv.id.clone();
                            let dismiss_id = inv.id.clone();
                            let running = running.clone();
                            let game = inv
                                .game_name
                                .clone()
                                .unwrap_or_else(|| format!("Steam App {}", inv.appid));
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.45))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(format!("{} invited you", inv.friend_name)),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(rems(1.0))
                                                .text_color(rgb(theme::TEXT_MID))
                                                .child(game),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.3))
                                        .child(
                                            div()
                                                .id(("ov-accept-inv", idx))
                                                .px(rems(0.6))
                                                .py(rems(0.25))
                                                .rounded_full()
                                                .bg(rgb(theme::ACCENT))
                                                .text_color(rgb(0x16181a))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_size(rems(1.0))
                                                .cursor_pointer()
                                                .child("Join")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let backend = this.backend.clone();
                                                    let owner = this.owner.clone();
                                                    let id = inv_id.clone();
                                                    let running = running.clone();
                                                    cx.spawn(async move |this, cx| {
                                                        let res = cx
                                                            .background_executor()
                                                            .spawn(async move {
                                                                backend
                                                                    .social_accept_invite(&id, &running)
                                                            })
                                                            .await;
                                                        this.update(cx, |this, cx| {
                                                            this.social =
                                                                this.backend.social_snapshot();
                                                            cx.notify();
                                                        })
                                                        .ok();
                                                        if let Err(err) = res {
                                                            owner
                                                                .update(cx, |launcher, cx| {
                                                                    launcher.push_overlay_toast(
                                                                        ToastKind::Error,
                                                                        "Join failed",
                                                                        Some(err),
                                                                        cx,
                                                                    );
                                                                })
                                                                .ok();
                                                        }
                                                    })
                                                    .detach();
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id(("ov-dismiss-inv", idx))
                                                .px(rems(0.35))
                                                .cursor_pointer()
                                                .text_color(rgb(theme::TEXT_MID))
                                                .child(icon("close").size(rems(0.78)).text_color(rgb(theme::TEXT_MID)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.backend.social_dismiss_invite(&dismiss_id);
                                                    this.social = this.backend.social_snapshot();
                                                    cx.notify();
                                                })),
                                        ),
                                )
                        })),
                )
            })
            .child(
                pill()
                    .w_full()
                    .rounded(rems(1.3))
                    .p(rems(0.65))
                    .border_1()
                    .border_color(rgba(0xffffff16))
                    .flex_col()
                    .items_stretch()
                    .gap(rems(0.25))
                    .when(online_friends.is_empty(), |d| {
                        d.child(
                            div()
                                .p(rems(0.8))
                                .text_center()
                                .text_color(rgb(theme::TEXT_DIM))
                                .child("No friends online"),
                        )
                    })
                    .children(online_friends.into_iter().map(|friend| {
                        let fid = friend.steam_id;
                        let in_game = friend.in_game.is_some();
                        let joinable = friend.in_game.as_ref().is_some_and(|g| g.is_joinable());
                        let running = running.clone();
                        div()
                            .id(("ov-friend", fid as usize))
                            .px(rems(0.45))
                            .py(rems(0.4))
                            .rounded(rems(0.75))
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.chat_friend = Some(fid);
                                this.backend.social_mark_read(fid);
                                this.social = this.backend.social_snapshot();
                                cx.notify();
                            }))
                            .child(avatar_badge(
                                friend.avatar_path.as_ref(),
                                friend.display_name(),
                                status_color(friend.state, in_game),
                                2.0,
                            ))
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
                                            .gap(rems(0.3))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(friend.display_name().to_owned()),
                                            )
                                            .when(friend.unread_count > 0, |d| {
                                                d.child(
                                                    div()
                                                        .px(rems(0.32))
                                                        .rounded_full()
                                                        .bg(rgb(theme::ACCENT))
                                                        .text_color(rgb(0x16181a))
                                                        .text_size(rems(1.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .child(friend.unread_count.to_string()),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(rems(1.0))
                                            .text_color(rgb(theme::TEXT_DIM))
                                            .child(friend_subtitle(friend)),
                                    ),
                            )
                            .when(joinable, |d| {
                                d.child(
                                    div()
                                        .id(("ov-join-fr", fid as usize))
                                        .px(rems(0.5))
                                        .py(rems(0.2))
                                        .rounded_full()
                                        .bg(rgba(theme::ACCENT_SOFT))
                                        .text_color(rgb(theme::ACCENT_HI))
                                        .text_size(rems(1.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .cursor_pointer()
                                        .child("Join")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let backend = this.backend.clone();
                                            let owner = this.owner.clone();
                                            let running = running.clone();
                                            cx.spawn(async move |_, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        backend.social_join_friend(fid, &running)
                                                    })
                                                    .await;
                                                if let Err(err) = res {
                                                    owner
                                                        .update(cx, |launcher, cx| {
                                                            launcher.push_overlay_toast(
                                                                ToastKind::Error,
                                                                "Join failed",
                                                                Some(err),
                                                                cx,
                                                            );
                                                        })
                                                        .ok();
                                                }
                                            })
                                            .detach();
                                        })),
                                )
                            })
                            .when(can_invite && friend.state.is_online(), |d| {
                                d.child(
                                    div()
                                        .id(("ov-inv-fr", fid as usize))
                                        .px(rems(0.55))
                                        .py(rems(0.2))
                                        .rounded_full()
                                        .bg(rgba(theme::INK_ELEVATED))
                                        .text_color(rgb(theme::TEXT_HI))
                                        .text_size(rems(1.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor_pointer()
                                        .child("Invite")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let backend = this.backend.clone();
                                            let owner = this.owner.clone();
                                            cx.spawn(async move |_, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        backend.social_invite_friend(fid)
                                                    })
                                                    .await;
                                                owner
                                                    .update(cx, |launcher, cx| match res {
                                                        Ok(()) => launcher.push_overlay_toast(
                                                            ToastKind::GameInvite,
                                                            "Invite sent",
                                                            None,
                                                            cx,
                                                        ),
                                                        Err(err) => launcher.push_overlay_toast(
                                                            ToastKind::Error,
                                                            "Invite failed",
                                                            Some(err),
                                                            cx,
                                                        ),
                                                    })
                                                    .ok();
                                            })
                                            .detach();
                                        })),
                                )
                            })
                    })),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> Div {
        let cfg = self.backend.overlay_config();
        let replay_status = self.backend.replay_status();
        let replay_hint = cfg.replay_chord_label();
        let owner_replay = self.owner.clone();
        let owner_shot = self.owner.clone();

        let has_running_game = !self.context.pids.is_empty() && self.context.game.is_some();
        let row_focus = |row: usize| self.tab == OverlayTab::Controls && self.focus_row == row;
        let wifi_on = self.system.wifi_connected;
        let bt_on = self.system.bluetooth_powered.unwrap_or(false);
        let brightness = self.system.brightness_percent;
        let running_key = self.context.game.as_ref().map(|g| g.key.clone());

        let system_card = pill()
            .w_full()
            .rounded(rems(1.3))
            .p(rems(0.85))
            .border_1()
            .border_color(rgba(theme::HAIRLINE))
            .when(row_focus(0), |d| d.bg(rgba(theme::FOCUSED)))
            .flex_col()
            .items_stretch()
            .gap(rems(0.55))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.4))
                    .child(
                        chip_button(
                            "ov-wifi-toggle",
                            if wifi_on { "Wi-Fi On" } else { "Wi-Fi Off" },
                            wifi_on,
                        )
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next = !wifi_on;
                            this.system.wifi_connected = next;
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = system::toggle_wifi(next);
                                })
                                .detach();
                            cx.notify();
                        })),
                    )
                    .child(
                        chip_button("ov-bt-toggle", if bt_on { "BT On" } else { "BT Off" }, bt_on)
                            .flex_1()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = !bt_on;
                                this.system.bluetooth_powered = Some(next);
                                cx.background_executor()
                                    .spawn(async move {
                                        let _ = system::toggle_bluetooth(next);
                                    })
                                    .detach();
                                cx.notify();
                            })),
                    ),
            )
            .when_some(brightness, |d, pct| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.4))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.4))
                                .text_color(rgb(theme::TEXT_HI))
                                .child(icon("sun").size(rems(1.1)))
                                .child(format!("{pct}%")),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(rems(0.3))
                                .child(chip_button("ov-bright-dn", "−", false).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let next = pct.saturating_sub(10).max(5);
                                        this.system.brightness_percent = Some(next);
                                        cx.background_executor()
                                            .spawn(async move {
                                                let _ = system::set_brightness_percent(next);
                                            })
                                            .detach();
                                        cx.notify();
                                    }),
                                ))
                                .child(chip_button("ov-bright-up", "+", false).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let next = (pct + 10).min(100);
                                        this.system.brightness_percent = Some(next);
                                        cx.background_executor()
                                            .spawn(async move {
                                                let _ = system::set_brightness_percent(next);
                                            })
                                            .detach();
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            .when(has_running_game, |d| {
                let key = running_key.clone().unwrap_or_default();
                let owner_quit = self.owner.clone();
                d.child(
                    chip_button("ov-quit-game", "Quit Running Game", row_focus(6))
                        .w_full()
                        .text_color(rgb(theme::DANGER))
                        .on_click(move |_, _, cx| {
                            owner_quit
                                .update(cx, |launcher, cx| {
                                    launcher.quit_running_game(key.clone(), cx);
                                    launcher.close_overlay_window(cx);
                                })
                                .ok();
                        }),
                )
            });

        let actions_card = pill()
            .w_full()
            .rounded(rems(1.3))
            .p(rems(0.85))
            .border_1()
            .border_color(rgba(theme::HAIRLINE))
            .when(row_focus(4) || row_focus(5), |d| d.bg(rgba(theme::FOCUSED)))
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
                            .text_color(rgb(0xdce6e1))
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
                            .min_h(rems(2.3))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgba(0xffffff12))
                            .px(rems(0.75))
                            .py(rems(0.35))
                            .child(
                                text_input("ov-note-input")
                                    .state(self.note_input.downgrade())
                                    .placeholder("Quick note for this game…")
                                    .placeholder_color(rgb(0x9fb3a8))
                                    .caret_color(rgb_to_hsla(rgb(0xf0f8f3))),
                            ),
                    )
                    .child(chip_button("ov-save-note", "Note", false).on_click(
                        cx.listener(|this, _, _, cx| this.save_note(cx)),
                    )),
            );

        let audio_card = self.render_audio_card(cx);
        let media_card = self.render_media_card(cx);

        let stack = div()
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .child(system_card)
            .child(actions_card)
            .child(audio_card.when(row_focus(1), |d| {
                d.bg(rgba(theme::FOCUSED))
            }))
            .when_some(media_card, |d, card| d.child(card));

        #[cfg(target_os = "linux")]
        let stack = stack.child(
            self.render_linux_perf_card(cx)
                .when(row_focus(2) || row_focus(3), |d| {
                    d.bg(rgba(theme::FOCUSED))
                }),
        );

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
                            .text_color(if app.is_game {
                                rgb(0xf0f8f3)
                            } else {
                                rgb(0xc8d2cd)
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
                                .font_weight(FontWeight::MEDIUM)
                                .child(title),
                        )
                        .when(!player.artist.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_color(rgb(0xb4c0ba))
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
                            .text_color(rgb(0xdce6e1))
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
                    .text_color(rgb(0xdce6e1))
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

    pub(crate) fn on_gamepad(&mut self, button: GamepadButton, cx: &mut Context<Self>) {
        match button {
            GamepadButton::B => {
                if self.tab == OverlayTab::Friends && self.chat_friend.is_some() {
                    self.chat_friend = None;
                    cx.notify();
                    return;
                }
                self.owner
                    .update(cx, |launcher, cx| launcher.close_overlay_window(cx))
                    .ok();
                return;
            }
            GamepadButton::LB => {
                self.tab = match self.tab {
                    OverlayTab::Controls => OverlayTab::Achievements,
                    OverlayTab::Friends => OverlayTab::Controls,
                    OverlayTab::Achievements => OverlayTab::Friends,
                };
                if self.tab == OverlayTab::Friends {
                    self.social = self.backend.social_snapshot();
                }
                cx.notify();
                return;
            }
            GamepadButton::RB => {
                self.tab = match self.tab {
                    OverlayTab::Controls => OverlayTab::Friends,
                    OverlayTab::Friends => OverlayTab::Achievements,
                    OverlayTab::Achievements => OverlayTab::Controls,
                };
                if self.tab == OverlayTab::Friends {
                    self.social = self.backend.social_snapshot();
                }
                cx.notify();
                return;
            }
            _ => {}
        }

        if self.tab != OverlayTab::Controls {
            return;
        }

        let max_row = if !self.context.pids.is_empty() && self.context.game.is_some() {
            6
        } else {
            5
        };
        match button {
            GamepadButton::Up => {
                self.focus_row = if self.focus_row == 0 {
                    max_row
                } else {
                    self.focus_row - 1
                };
                cx.notify();
            }
            GamepadButton::Down => {
                self.focus_row = if self.focus_row >= max_row {
                    0
                } else {
                    self.focus_row + 1
                };
                cx.notify();
            }
            GamepadButton::Left | GamepadButton::Right => {
                let delta: i8 = if button == GamepadButton::Right { 1 } else { -1 };
                match self.focus_row {
                    0 => {
                        if let Some(pct) = self.system.brightness_percent {
                            let next = (pct as i16 + i16::from(delta) * 10).clamp(5, 100) as u8;
                            self.system.brightness_percent = Some(next);
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = system::set_brightness_percent(next);
                                })
                                .detach();
                            cx.notify();
                        }
                    }
                    1 => {
                        let step = delta * 5;
                        if let Some(a) = &mut self.audio {
                            a.volume = (a.volume as i16 + i16::from(step)).clamp(0, 150) as u16;
                            a.muted = false;
                        }
                        cx.background_executor()
                            .spawn(async move {
                                audio::step_master_volume(step);
                            })
                            .detach();
                        cx.notify();
                    }
                    2 => {
                        #[cfg(target_os = "linux")]
                        {
                            let next = if delta > 0 {
                                (self.fps_limit_index + 1).min(FPS_LIMIT_PRESETS.len() - 1)
                            } else {
                                self.fps_limit_index.saturating_sub(1)
                            };
                            if next != self.fps_limit_index {
                                self.fps_limit_index = next;
                                let limit = FPS_LIMIT_PRESETS[next];
                                let pids = self.context.pids.clone();
                                let hidden = self.mangohud_hidden;
                                cx.background_executor()
                                    .spawn(async move {
                                        let _ = set_live_fps_limit(&pids, limit, hidden);
                                    })
                                    .detach();
                                cx.notify();
                            }
                        }
                    }
                    _ => {}
                }
            }
            GamepadButton::A => match self.focus_row {
                0 => {
                    let next = !self.system.wifi_connected;
                    self.system.wifi_connected = next;
                    cx.background_executor()
                        .spawn(async move {
                            let _ = system::toggle_wifi(next);
                        })
                        .detach();
                    cx.notify();
                }
                1 => {
                    if let Some(a) = &mut self.audio {
                        let next = !a.muted;
                        a.muted = next;
                        cx.background_executor()
                            .spawn(async move { audio::set_master_muted(next) })
                            .detach();
                        cx.notify();
                    }
                }
                2 => {
                    #[cfg(target_os = "linux")]
                    {
                        self.fps_limit_index = (self.fps_limit_index + 1) % FPS_LIMIT_PRESETS.len();
                        let limit = FPS_LIMIT_PRESETS[self.fps_limit_index];
                        let pids = self.context.pids.clone();
                        let hidden = self.mangohud_hidden;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = set_live_fps_limit(&pids, limit, hidden);
                            })
                            .detach();
                        cx.notify();
                    }
                }
                3 => {
                    #[cfg(target_os = "linux")]
                    {
                        self.mangohud_hidden = !self.mangohud_hidden;
                        let hidden = self.mangohud_hidden;
                        let limit = FPS_LIMIT_PRESETS[self.fps_limit_index];
                        cx.background_executor()
                            .spawn(async move {
                                let _ = set_mangohud_override(Some(&MangoHudOverride {
                                    hidden,
                                    fps_limit: (limit > 0).then_some(limit),
                                }));
                            })
                            .detach();
                        cx.notify();
                    }
                }
                4 => {
                    self.owner
                        .update(cx, |launcher, cx| launcher.trigger_screenshot(cx))
                        .ok();
                }
                5 => {
                    self.owner
                        .update(cx, |launcher, cx| launcher.trigger_save_replay(cx))
                        .ok();
                }
                6 => {
                    if let Some(game) = &self.context.game {
                        let key = game.key.clone();
                        self.owner
                            .update(cx, |launcher, cx| {
                                launcher.quit_running_game(key, cx);
                                launcher.close_overlay_window(cx);
                            })
                            .ok();
                    }
                }
                _ => {}
            },
            _ => {}
        }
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
                .text_color(rgb(0xb4c0ba))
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
                        rgba(0xffffff1a)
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if ach.unlocked {
                                        rgb(0xf0f8f3)
                                    } else {
                                        rgb(0xc6d4cc)
                                    })
                                    .child(ach.name.clone()),
                            )
                            .when_some(ach.description_text(), |d, desc| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_color(rgb(0xb4c0ba))
                                        .child(desc.to_owned()),
                                )
                            }),
                    )
                    .child(if ach.unlocked {
                        icon("check")
                            .size(rems(1.))
                            .text_color(rgb(0xf0f8f3))
                            .into_any_element()
                    } else {
                        div()
                            .text_color(rgb(0xb4c0ba))
                            .child(format!("{pct}%"))
                            .into_any_element()
                    })
            }))
    }
}

impl Render for OverlayCapsule {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgba(0x00000000))
            .p(rems(0.5))
            .flex()
            .flex_col()
            .gap(rems(0.55))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => this.on_gamepad(GamepadButton::B, cx),
                    "up" => this.on_gamepad(GamepadButton::Up, cx),
                    "down" => this.on_gamepad(GamepadButton::Down, cx),
                    "left" => this.on_gamepad(GamepadButton::Left, cx),
                    "right" => this.on_gamepad(GamepadButton::Right, cx),
                    "enter" => this.on_gamepad(GamepadButton::A, cx),
                    "[" => this.on_gamepad(GamepadButton::LB, cx),
                    "]" => this.on_gamepad(GamepadButton::RB, cx),
                    _ => {}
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
                        OverlayTab::Friends => self.render_friends(window, cx),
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
        window.set_rem_size(px(16.));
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
                    ToastKind::AchievementUnlocked => rgb(0xf0f8f3),
                    ToastKind::ReplaySaved => rgb(0xdce6e1),
                    ToastKind::ScreenshotSaved | ToastKind::NoteSaved => rgb(0xdce6e1),
                    ToastKind::FriendMessage => rgb(0x66c0f4),
                    ToastKind::GameInvite => rgb(theme::ACCENT_HI),
                    ToastKind::Error => rgb(0xff9b9b),
                };
                let icon_name = match toast.kind {
                    ToastKind::AchievementUnlocked => "star",
                    ToastKind::ReplaySaved => "play",
                    ToastKind::ScreenshotSaved => "eye",
                    ToastKind::NoteSaved => "edit",
                    ToastKind::FriendMessage => "message-circle",
                    ToastKind::GameInvite => "gamepad",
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
                                    .child(toast.title),
                            )
                            .when_some(toast.subtitle, |d, sub| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_color(rgb(0xb4c0ba))
                                        .child(sub),
                                )
                            }),
                    )
            }))
    }
}

pub(crate) struct OverlayRuntime {
    pub capsule_window: Option<AnyWindowHandle>,
    pub capsule_entity: Option<Entity<OverlayCapsule>>,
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
            capsule_entity: None,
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
    let display_bounds = cx
        .primary_display()
        .map(|d| d.bounds())
        .unwrap_or_else(|| Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1280.), px(800.)),
        });
    let fallback_origin = match edge {
        OverlayEdge::Right => point(
            (display_bounds.origin.x + display_bounds.size.width - px(width + 16.))
                .max(display_bounds.origin.x + px(16.)),
            display_bounds.origin.y + px(60.),
        ),
        OverlayEdge::Left => point(
            display_bounds.origin.x + px(16.),
            display_bounds.origin.y + px(60.),
        ),
    };
    let bounds = Bounds {
        origin: fallback_origin,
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
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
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
                                        OverlayEvent::Navigate(button) => {
                                            if let Some(capsule) = this.overlay.capsule_entity.clone() {
                                                capsule.update(cx, |cap, cx| {
                                                    cap.on_gamepad(button, cx);
                                                });
                                            }
                                        }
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
        if self.console_mode && self.active_running_game().is_none() {
            self.toggle_deck_qam(cx);
            return;
        }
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
                self.overlay.capsule_entity = handle.entity(cx).ok();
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
        self.overlay.capsule_entity = None;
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
