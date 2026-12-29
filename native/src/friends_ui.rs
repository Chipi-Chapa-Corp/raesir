use crate::{
    Launcher,
    icons::icon,
    theme,
    views::{input_container, secondary_button},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::steam::social::{
    ChatMessage, FriendGame, FriendInfo, GameInvite, PersonaState, SocialSnapshot,
    format_local_hhmm,
};
use std::sync::Arc;

const COLOR_IN_GAME: u32 = 0x7bd88f;
const COLOR_ONLINE: u32 = 0x66c0f4;
const COLOR_OFFLINE: u32 = 0x6f7d76;

const TEXT_TITLE: f32 = 1.35;
const TEXT_BODY: f32 = 1.2;
const TEXT_META: f32 = crate::CARD_TITLE_FONT_SIZE;

pub(crate) struct FriendsPanelState {
    pub open: bool,
    pub selected_friend: Option<u64>,
    pub show_offline: bool,
    pub status_menu_open: bool,
    pub search: Entity<EditableTextState>,
    pub chat_input: Entity<EditableTextState>,
    pub friends_scroll: ScrollHandle,
    pub chat_scroll: ScrollHandle,
    pub busy: bool,
    pub starting_steam_until: Option<std::time::Instant>,
    pub error: Option<String>,
}

impl FriendsPanelState {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        Self {
            open: false,
            selected_friend: None,
            show_offline: false,
            status_menu_open: false,
            search: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
            chat_input: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
            friends_scroll: ScrollHandle::new(),
            chat_scroll: ScrollHandle::new(),
            busy: false,
            starting_steam_until: None,
            error: None,
        }
    }
}

pub(crate) fn status_color(state: PersonaState, in_game: bool) -> u32 {
    if in_game {
        COLOR_IN_GAME
    } else {
        match state {
            PersonaState::Online | PersonaState::LookingToPlay | PersonaState::LookingToTrade => {
                COLOR_ONLINE
            }
            PersonaState::Away | PersonaState::Snooze => theme::WARNING,
            PersonaState::Busy => theme::DANGER,
            PersonaState::Offline | PersonaState::Invisible => COLOR_OFFLINE,
        }
    }
}

pub(crate) fn friend_subtitle(friend: &FriendInfo) -> String {
    if let Some(game) = &friend.in_game {
        let title = game
            .game_name
            .clone()
            .unwrap_or_else(|| format!("Steam App {}", game.appid));
        let mut parts = vec![title];
        if let Some(rp) = &game.rich_presence_status {
            parts.push(rp.clone());
        } else if let Some(extra) = &game.extra_info {
            parts.push(extra.clone());
        }
        if let Some(size) = game.party_size {
            parts.push(format!("Party of {size}"));
        }
        parts.join(" · ")
    } else {
        friend.state.label().to_owned()
    }
}

pub(crate) fn format_time(timestamp: u64) -> String {
    format_local_hhmm(timestamp)
}

pub(crate) fn avatar_badge(
    avatar_path: Option<&std::path::PathBuf>,
    name: &str,
    dot_color: u32,
    size_rems: f32,
) -> Div {
    let initial = name
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    div()
        .relative()
        .size(rems(size_rems))
        .flex_none()
        .child(if let Some(path) = avatar_path {
            img(path.clone())
                .size_full()
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            div()
                .size_full()
                .rounded_full()
                .bg(rgba(theme::INK_ELEVATED))
                .flex()
                .items_center()
                .justify_center()
                .text_size(rems((size_rems * 0.44).max(TEXT_META)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_HI))
                .child(initial)
                .into_any_element()
        })
        .child(
            div()
                .absolute()
                .right(px(0.))
                .bottom(px(0.))
                .size(rems(0.55))
                .rounded_full()
                .bg(rgb(dot_color))
                .border_2()
                .border_color(rgb(0x1b1d1f)),
        )
}

fn primary_join_button(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(rems(2.55))
        .px(rems(1.05))
        .rounded_full()
        .bg(rgb(0xf0f8f3))
        .text_color(rgb(0x1a1c1e))
        .text_size(rems(TEXT_BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .gap(rems(0.4))
        .hover(|s| s.bg(rgb(0xffffff)))
        .child(icon("play").size(rems(1.0)).text_color(rgb(0x1a1c1e)))
        .child(label)
}

fn icon_btn(id: impl Into<ElementId>, name: &'static str, size_rems: f32) -> Stateful<Div> {
    div()
        .id(id)
        .size(rems(2.5))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
        .child(icon(name).size(rems(size_rems)).text_color(rgb(theme::TEXT_MID)))
}

fn game_art_thumb(cover: Option<Arc<RenderImage>>, width: f32, height: f32) -> Div {
    div()
        .w(rems(width))
        .h(rems(height))
        .flex_none()
        .rounded(rems(0.55))
        .overflow_hidden()
        .bg(rgba(0x00000044))
        .when_some(cover.clone(), |d, poster| {
            d.child(
                img(poster)
                    .size_full()
                    .rounded(rems(0.55))
                    .object_fit(ObjectFit::Cover),
            )
        })
        .when(cover.is_none(), |d| {
            d.flex()
                .items_center()
                .justify_center()
                .child(icon("steam").size(rems(1.3)))
        })
}

impl Launcher {
    fn steam_game_cover(&self, appid: u32) -> Option<Arc<RenderImage>> {
        if appid == 0 {
            return None;
        }
        let target = appid.to_string();
        self.games
            .iter()
            .chain(self.store_games.iter())
            .find(|g| g.source.store == "steam" && g.source.id == target)
            .and_then(|g| g.poster.clone().or_else(|| g.card_poster.clone()))
    }

    pub(crate) fn sync_active_social_chat(&self, window_active: bool) {
        let active = (window_active && self.friends_panel.open)
            .then_some(self.friends_panel.selected_friend)
            .flatten();
        self.backend.social_set_active_chat(active);
    }

    fn is_starting_steam(&self) -> bool {
        !self.social.connected
            && (self.friends_panel.busy
                || self
                    .friends_panel
                    .starting_steam_until
                    .is_some_and(|until| std::time::Instant::now() < until)
                || self.social.error.as_deref() == Some("Starting Steam in background…"))
    }

    pub(crate) fn toggle_friends(&mut self, cx: &mut Context<Self>) {
        self.friends_panel.open = !self.friends_panel.open;
        if self.friends_panel.open {
            self.menu = false;
            self.downloads_open = false;
            self.game_menu = None;
            self.friends_panel.error = None;
            self.backend.social_refresh();
            if !self.social.connected && self.social.steam_available && !self.is_starting_steam() {
                self.start_steam_silent(cx);
            }
        } else {
            self.friends_panel.status_menu_open = false;
        }
        cx.notify();
    }

    pub(crate) fn open_friend_chat(&mut self, friend_id: u64, cx: &mut Context<Self>) {
        self.friends_panel.open = true;
        self.friends_panel.selected_friend = Some(friend_id);
        self.friends_panel.error = None;
        self.backend.social_mark_read(friend_id);
        self.social = self.backend.social_snapshot();
        self.friends_panel.chat_scroll.scroll_to_bottom();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(220))
                .await;
            let snap = cx
                .background_executor()
                .spawn(async move { backend.social_snapshot() })
                .await;
            this.update(cx, |this, cx| {
                if this.social.version != snap.version {
                    this.social = snap;
                    if this.friends_panel.selected_friend == Some(friend_id) {
                        this.friends_panel.chat_scroll.scroll_to_bottom();
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn running_steam_appids(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for key in self.game_activity.keys() {
            if let Some(raw) = key.strip_prefix("steam:")
                && let Ok(id) = raw.parse::<u32>()
                && !out.contains(&id)
            {
                out.push(id);
            }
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

    pub(crate) fn set_steam_persona_state(&mut self, state: PersonaState, cx: &mut Context<Self>) {
        self.friends_panel.status_menu_open = false;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_set_status(state) })
                .await;
            this.update(cx, |this, cx| {
                if let Err(err) = res {
                    this.friends_panel.error = Some(err);
                } else {
                    this.friends_panel.error = None;
                    this.social = this.backend.social_snapshot();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn send_active_friend_message(&mut self, cx: &mut Context<Self>) {
        let Some(friend_id) = self.friends_panel.selected_friend else {
            return;
        };
        let text = self
            .friends_panel
            .chat_input
            .read(cx)
            .as_str()
            .trim()
            .to_owned();
        if text.is_empty() {
            return;
        }
        self.friends_panel
            .chat_input
            .update(cx, |s, cx| s.emplace("", cx));
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_send_message(friend_id, &text) })
                .await;
            this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.friends_panel.error = None;
                        this.social = this.backend.social_snapshot();
                        this.friends_panel.chat_scroll.scroll_to_bottom();
                    }
                    Err(err) => {
                        this.friends_panel.error = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn join_steam_friend(&mut self, friend_id: u64, cx: &mut Context<Self>) {
        let running = self.running_steam_appids();
        let backend = self.backend.clone();
        self.friends_panel.busy = true;
        self.friends_panel.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_join_friend(friend_id, &running) })
                .await;
            this.update(cx, |this, cx| {
                this.friends_panel.busy = false;
                match res {
                    Ok(()) => this.notice("Joining friend's game…".into(), cx),
                    Err(err) => this.friends_panel.error = Some(err),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn accept_steam_invite(&mut self, invite_id: String, cx: &mut Context<Self>) {
        let running = self.running_steam_appids();
        let backend = self.backend.clone();
        self.friends_panel.busy = true;
        self.friends_panel.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_accept_invite(&invite_id, &running) })
                .await;
            this.update(cx, |this, cx| {
                this.friends_panel.busy = false;
                this.social = this.backend.social_snapshot();
                match res {
                    Ok(()) => this.notice("Joining invited game…".into(), cx),
                    Err(err) => this.friends_panel.error = Some(err),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn invite_steam_friend(&mut self, friend_id: u64, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self.friends_panel.error = None;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_invite_friend(friend_id) })
                .await;
            this.update(cx, |this, cx| {
                match res {
                    Ok(()) => this.notice("Game invite sent".into(), cx),
                    Err(err) => this.friends_panel.error = Some(err),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn start_steam_silent(&mut self, cx: &mut Context<Self>) {
        if self.social.connected || self.is_starting_steam() {
            return;
        }
        let backend = self.backend.clone();
        self.friends_panel.busy = true;
        self.friends_panel.starting_steam_until =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(40));
        self.friends_panel.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.social_start_steam() })
                .await;
            this.update(cx, |this, cx| {
                this.friends_panel.busy = false;
                match res {
                    Ok(()) => this.notice("Starting Steam in background…".into(), cx),
                    Err(err) => {
                        this.friends_panel.starting_steam_until = None;
                        this.friends_panel.error = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn render_friends_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let snap: &SocialSnapshot = &self.social;
        let selected_friend = self
            .friends_panel
            .selected_friend
            .and_then(|id| snap.friends.iter().find(|f| f.steam_id == id));
        let panel_width = if selected_friend.is_some() { 60. } else { 30. };
        let top_offset = self.header_state.bottom() + 0.55;
        let max_h = (self.viewport_height / self.zoom - top_offset - 1.2).clamp(22., 46.);

        let panel = theme::ink_popover()
            .id("friends-panel")
            .absolute()
            .top(rems(top_offset))
            .right(rems(1.1))
            .w(rems(panel_width))
            .h(rems(max_h))
            .rounded(rems(1.3))
            .flex()
            .flex_row()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(selected_friend, |d, friend| {
                d.child(self.render_chat_column(snap, friend, window, cx))
                    .child(div().w(px(1.)).h_full().bg(rgba(theme::HAIRLINE)))
            })
            .child(self.render_friends_list_column(snap, window, cx));

        div()
            .id("friends-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.friends_panel.open = false;
                    this.friends_panel.status_menu_open = false;
                    cx.notify();
                }),
            )
            .child(panel)
    }

    fn render_friends_header(&self, snap: &SocialSnapshot, cx: &mut Context<Self>) -> Div {
        let can_set_status = snap.connected && snap.capabilities.can_set_status;
        let me_name = snap
            .me
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "Friends".into());
        let me_state = snap
            .me
            .as_ref()
            .map(|m| m.state)
            .unwrap_or(PersonaState::Offline);
        let me_in_game = snap.me.as_ref().is_some_and(|m| m.in_game.is_some());
        let dot = status_color(me_state, me_in_game);

        div()
            .flex()
            .flex_col()
            .px(rems(1.15))
            .pt(rems(1.0))
            .pb(rems(0.8))
            .gap(rems(0.65))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.65))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.7))
                            .min_w_0()
                            .flex_1()
                            .child(if let Some(me) = &snap.me {
                                avatar_badge(me.avatar_path.as_ref(), &me.name, dot, 2.8)
                            } else {
                                div()
                                    .size(rems(2.8))
                                    .rounded_full()
                                    .bg(rgba(theme::INK_ELEVATED))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("steam").size(rems(1.25)))
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(rems(TEXT_TITLE))
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child(me_name),
                                    )
                                    .child(
                                        div()
                                            .id("friends-status-toggle")
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.25))
                                            .text_size(rems(TEXT_META))
                                            .text_color(if me_in_game {
                                                rgb(COLOR_IN_GAME)
                                            } else {
                                                rgb(theme::TEXT_DIM)
                                            })
                                            .when(can_set_status, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.text_color(rgb(theme::TEXT_HI)))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.friends_panel.status_menu_open =
                                                            !this.friends_panel.status_menu_open;
                                                        cx.notify();
                                                    }))
                                            })
                                            .child(if snap.connected {
                                                if let Some(game) =
                                                    snap.me.as_ref().and_then(|m| m.in_game.as_ref())
                                                {
                                                    format!(
                                                        "Playing {}",
                                                        game.game_name
                                                            .clone()
                                                            .unwrap_or_else(|| format!(
                                                                "App {}",
                                                                game.appid
                                                            ))
                                                    )
                                                } else {
                                                    me_state.label().to_owned()
                                                }
                                            } else {
                                                "Offline".into()
                                            })
                                            .when(
                                                can_set_status
                                                    && snap
                                                        .me
                                                        .as_ref()
                                                        .is_none_or(|m| m.in_game.is_none()),
                                                |d| {
                                                    d.child(
                                                        icon(if self.friends_panel.status_menu_open {
                                                            "collapse"
                                                        } else {
                                                            "expand"
                                                        })
                                                        .size(rems(0.72))
                                                        .text_color(rgb(theme::TEXT_DIM)),
                                                    )
                                                },
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.15))
                            .child(icon_btn("friends-refresh-btn", "sync", 0.92).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.backend.social_refresh();
                                    this.social = this.backend.social_snapshot();
                                    cx.notify();
                                }),
                            ))
                            .child(if self.console_mode {
                                crate::console::glyphs::modal_close_button(
                                    "friends-close-btn",
                                    true,
                                    self.gamepad_family,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.friends_panel.open = false;
                                    this.friends_panel.status_menu_open = false;
                                    cx.notify();
                                }))
                            } else {
                                icon_btn("friends-close-btn", "close", 0.92).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.friends_panel.open = false;
                                        this.friends_panel.status_menu_open = false;
                                        cx.notify();
                                    }),
                                )
                            }),
                    ),
            )
            .when(self.friends_panel.status_menu_open && can_set_status, |d| {
                d.child(
                    div()
                        .w_full()
                        .p(rems(0.2))
                        .rounded_full()
                        .bg(rgba(0x00000044))
                        .flex()
                        .items_center()
                        .gap(rems(0.15))
                        .children(
                            [
                                PersonaState::Online,
                                PersonaState::Away,
                                PersonaState::Invisible,
                                PersonaState::Offline,
                            ]
                            .into_iter()
                            .map(|st| {
                                let active = me_state == st;
                                div()
                                    .id(("status-opt", st.to_steam_enum() as usize))
                                    .flex_1()
                                    .py(rems(0.32))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(rems(0.28))
                                    .text_size(rems(TEXT_META))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if active {
                                        rgba(0xffffff20)
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if active {
                                        rgb(theme::TEXT_HI)
                                    } else {
                                        rgb(theme::TEXT_DIM)
                                    })
                                    .hover(move |s| {
                                        s.bg(if active {
                                            rgba(0xffffff28)
                                        } else {
                                            rgba(theme::HOVER_WASH)
                                        })
                                        .text_color(rgb(theme::TEXT_HI))
                                    })
                                    .child(
                                        div()
                                            .size(rems(0.36))
                                            .flex_none()
                                            .rounded_full()
                                            .bg(rgb(status_color(st, false))),
                                    )
                                    .child(st.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_steam_persona_state(st, cx);
                                    }))
                            }),
                        ),
                )
            })
    }

    fn render_friends_list_column(
        &self,
        snap: &SocialSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .w(rems(30.))
            .flex_none()
            .h_full()
            .min_h_0()
            .child(self.render_friends_header(snap, cx))
            .child(theme::hairline())
            .when_some(self.friends_panel.error.clone(), |d, err| {
                d.child(
                    div()
                        .px(rems(1.15))
                        .py(rems(0.55))
                        .bg(rgba(theme::DANGER_SOFT))
                        .text_size(rems(TEXT_META))
                        .text_color(rgb(theme::DANGER))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.45))
                        .child(div().flex_1().child(err))
                        .child(
                            icon_btn("friends-err-close", "close", 0.78)
                                .size(rems(1.6))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.friends_panel.error = None;
                                    cx.notify();
                                })),
                        ),
                )
            });

        if !snap.connected {
            let starting = self.is_starting_steam();
            return col.child(
                div()
                    .flex_1()
                    .p(rems(1.5))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(rems(0.75))
                    .child(icon("steam").size(rems(2.1)))
                    .child(
                        div()
                            .text_size(rems(TEXT_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_HI))
                            .child(if starting {
                                "Connecting to Steam…"
                            } else {
                                "Steam Friends offline"
                            }),
                    )
                    .child(
                        div()
                            .text_size(rems(TEXT_BODY))
                            .text_color(rgb(theme::TEXT_DIM))
                            .text_center()
                            .child(if starting {
                                "Connecting to Steam…".to_owned()
                            } else if self.deck.system_status.network
                                == raesir_backend::overlay::system::NetworkStatus::Offline
                            {
                                "You are offline. Reconnect to chat and join games.".into()
                            } else {
                                snap.error.clone().unwrap_or_else(|| {
                                    "Steam social bridge is disconnected.".into()
                                })
                            }),
                    )
                    .when(snap.steam_available && !starting, |d| {
                        d.child(
                            primary_join_button("friends-start-steam-btn", "Connect")
                                .mt(rems(0.35))
                                .h(rems(2.35))
                                .px(rems(1.1))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_steam_silent(cx);
                                })),
                        )
                    }),
            );
        }

        if !snap.invites.is_empty() {
            col = col.child(self.render_invites_strip(&snap.invites, cx));
        }

        let search_focus = self.friends_panel.search.focus_handle(cx);
        let search_active = search_focus.is_focused(window);
        let query = self
            .friends_panel
            .search
            .read(cx)
            .as_str()
            .trim()
            .to_lowercase();

        col = col.child(
            div()
                .px(rems(1.0))
                .pt(rems(0.7))
                .pb(rems(0.35))
                .child(
                    input_container()
                        .min_h(rems(2.75))
                        .px(rems(0.85))
                        .py(rems(0.4))
                        .gap(rems(0.5))
                        .when(search_active, |d| d.border_color(rgb(theme::ACCENT)))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.focus(&search_focus, cx);
                        })
                        .child(icon("search").size(rems(0.9)).text_color(rgb(theme::TEXT_DIM)))
                        .child(
                            text_input("friends-filter-input")
                                .state(self.friends_panel.search.downgrade())
                                .placeholder("Filter friends or games")
                                .placeholder_color(rgb(theme::TEXT_DIM))
                                .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                                .selection_color(rgb_to_hsla(rgba(theme::ACCENT_HOVER)))
                                .caret_blink_interval_500ms()
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .text_size(rems(TEXT_BODY))
                                .line_height(rems(1.65))
                                .text_color(rgb(theme::TEXT_HI)),
                        ),
                ),
        );

        let can_invite = snap.capabilities.can_invite
            && snap
                .me
                .as_ref()
                .and_then(|m| m.in_game.as_ref())
                .is_some_and(|g| g.is_joinable());

        let matches_query = |f: &&FriendInfo| {
            if query.is_empty() {
                return true;
            }
            f.display_name().to_lowercase().contains(&query)
                || f.name.to_lowercase().contains(&query)
                || f.in_game.as_ref().is_some_and(|g| {
                    g.game_name
                        .as_deref()
                        .is_some_and(|n| n.to_lowercase().contains(&query))
                })
        };

        let in_game: Vec<&FriendInfo> = snap
            .friends
            .iter()
            .filter(|f| f.in_game.is_some())
            .filter(matches_query)
            .collect();
        let online: Vec<&FriendInfo> = snap
            .friends
            .iter()
            .filter(|f| f.in_game.is_none() && f.state.is_online())
            .filter(matches_query)
            .collect();
        let offline: Vec<&FriendInfo> = snap
            .friends
            .iter()
            .filter(|f| f.in_game.is_none() && !f.state.is_online())
            .filter(matches_query)
            .collect();

        let show_offline = self.friends_panel.show_offline || !query.is_empty();

        col.child(
            div()
                .id("friends-list-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.friends_panel.friends_scroll)
                .px(rems(0.6))
                .pb(rems(0.85))
                .flex()
                .flex_col()
                .gap(rems(0.12))
                .when(!in_game.is_empty(), |d| {
                    d.child(section_heading("In game", in_game.len()))
                        .children(in_game.into_iter().map(|f| {
                            self.render_friend_row(f, can_invite, cx)
                        }))
                })
                .when(!online.is_empty(), |d| {
                    d.child(section_heading("Online", online.len()))
                        .children(online.into_iter().map(|f| {
                            self.render_friend_row(f, can_invite, cx)
                        }))
                })
                .when(!offline.is_empty(), |d| {
                    d.child(
                        div()
                            .id("friends-offline-toggle")
                            .px(rems(0.55))
                            .pt(rems(0.75))
                            .pb(rems(0.25))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .text_size(rems(TEXT_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT_DIM))
                            .hover(|s| s.text_color(rgb(theme::TEXT_MID)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.friends_panel.show_offline = !this.friends_panel.show_offline;
                                cx.notify();
                            }))
                            .child(format!("Offline · {}", offline.len()))
                            .child(
                                icon(if show_offline { "expand" } else { "next" })
                                    .size(rems(0.78))
                                    .text_color(rgb(theme::TEXT_DIM)),
                            ),
                    )
                    .when(show_offline, |d| {
                        d.children(offline.into_iter().map(|f| {
                            self.render_friend_row(f, false, cx)
                        }))
                    })
                })
                .when(snap.friends.is_empty(), |d| {
                    d.child(
                        div()
                            .p(rems(1.4))
                            .text_center()
                            .text_size(rems(TEXT_BODY))
                            .text_color(rgb(theme::TEXT_DIM))
                            .child("No Steam friends found"),
                    )
                }),
        )
    }

    fn render_invites_strip(&self, invites: &[GameInvite], cx: &mut Context<Self>) -> Div {
        div()
            .px(rems(1.0))
            .pt(rems(0.75))
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .children(invites.iter().enumerate().map(|(idx, inv)| {
                let accept_id = inv.id.clone();
                let dismiss_id = inv.id.clone();
                let cover = self.steam_game_cover(inv.appid);
                let game_label = inv
                    .game_name
                    .clone()
                    .unwrap_or_else(|| format!("Steam App {}", inv.appid));
                div()
                    .rounded(rems(0.9))
                    .bg(rgba(theme::INK_ELEVATED))
                    .p(rems(0.6))
                    .flex()
                    .items_center()
                    .gap(rems(0.65))
                    .child(game_art_thumb(cover, 2.35, 3.15))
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
                                    .text_size(rems(TEXT_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child(game_label),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(TEXT_META))
                                    .text_color(rgb(theme::TEXT_DIM))
                                    .child(format!("Invite from {}", inv.friend_name)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.25))
                            .child(
                                primary_join_button(("accept-invite", idx), "Join").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.accept_steam_invite(accept_id.clone(), cx);
                                    }),
                                ),
                            )
                            .child(
                                icon_btn(("dismiss-invite", idx), "close", 0.8)
                                    .size(rems(1.75))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.backend.social_dismiss_invite(&dismiss_id);
                                        this.social = this.backend.social_snapshot();
                                        cx.notify();
                                    })),
                            ),
                    )
            }))
    }

    fn render_friend_row(
        &self,
        friend: &FriendInfo,
        can_invite: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let fid = friend.steam_id;
        let selected = self.friends_panel.selected_friend == Some(fid);
        let in_game = friend.in_game.is_some();
        let joinable = friend.in_game.as_ref().is_some_and(|g| g.is_joinable());
        let dot = status_color(friend.state, in_game);
        let unread = friend.unread_count;

        div()
            .id(("friend-row", fid as usize))
            .px(rems(0.55))
            .py(rems(0.5))
            .rounded(rems(0.75))
            .flex()
            .items_center()
            .gap(rems(0.65))
            .cursor_pointer()
            .bg(if selected {
                rgba(theme::INK_ELEVATED)
            } else {
                rgba(0x00000000)
            })
            .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_friend_chat(fid, cx);
            }))
            .child(avatar_badge(
                friend.avatar_path.as_ref(),
                friend.display_name(),
                dot,
                2.7,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(rems(0.05))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(TEXT_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if friend.state == PersonaState::Offline && !in_game {
                                        rgb(theme::TEXT_DIM)
                                    } else {
                                        rgb(theme::TEXT_PRIMARY)
                                    })
                                    .child(friend.display_name().to_owned()),
                            )
                            .when(unread > 0 || friend.has_offline_messages, |d| {
                                d.child(theme::accent_dot(0.36)).when(unread > 1, |d| {
                                    d.child(
                                        div()
                                            .text_size(rems(TEXT_META))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::ACCENT))
                                            .child(unread.to_string()),
                                    )
                                })
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(rems(TEXT_META))
                            .text_color(if in_game {
                                rgb(COLOR_IN_GAME)
                            } else {
                                rgb(theme::TEXT_DIM)
                            })
                            .child(friend_subtitle(friend)),
                    ),
            )
            .when(joinable, |d| {
                d.child(
                    secondary_button(("join-friend", fid as usize), "Join").on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.join_steam_friend(fid, cx);
                        }),
                    ),
                )
            })
            .when(!joinable && can_invite && friend.state.is_online(), |d| {
                let my_game = self
                    .social
                    .me
                    .as_ref()
                    .and_then(|m| m.in_game.as_ref())
                    .and_then(|g| g.game_name.clone())
                    .unwrap_or_else(|| "your game".into());
                d.child(
                    crate::header::button_tooltip(
                        secondary_button(("invite-friend", fid as usize), "Invite"),
                        format!("Invite to {my_game}"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invite_steam_friend(fid, cx);
                    })),
                )
            })
    }

    fn render_chat_column(
        &self,
        snap: &SocialSnapshot,
        friend: &FriendInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let fid = friend.steam_id;
        let in_game = friend.in_game.is_some();
        let joinable = friend.in_game.as_ref().is_some_and(|g| g.is_joinable());
        let can_invite = snap.capabilities.can_invite
            && friend.state.is_online()
            && snap
                .me
                .as_ref()
                .and_then(|m| m.in_game.as_ref())
                .is_some_and(|g| g.is_joinable());
        let messages: &[ChatMessage] = snap
            .chats
            .get(&fid)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let input_focus = self.friends_panel.chat_input.focus_handle(cx);
        let input_active = input_focus.is_focused(window);

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(rems(1.15))
                    .pt(rems(1.0))
                    .pb(rems(0.8))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.6))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.65))
                            .min_w_0()
                            .flex_1()
                            .child(avatar_badge(
                                friend.avatar_path.as_ref(),
                                friend.display_name(),
                                status_color(friend.state, in_game),
                                2.8,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(rems(TEXT_TITLE))
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child(friend.display_name().to_owned()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(rems(TEXT_META))
                                            .text_color(if in_game {
                                                rgb(COLOR_IN_GAME)
                                            } else {
                                                rgb(theme::TEXT_DIM)
                                            })
                                            .child(friend_subtitle(friend)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.3))
                            .when(joinable, |d| {
                                d.child(
                                    primary_join_button("chat-join-btn", "Join").on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.join_steam_friend(fid, cx);
                                        }),
                                    ),
                                )
                            })
                            .when(can_invite, |d| {
                                let my_game = snap
                                    .me
                                    .as_ref()
                                    .and_then(|m| m.in_game.as_ref())
                                    .and_then(|g| g.game_name.clone())
                                    .unwrap_or_else(|| "your game".into());
                                d.child(
                                    crate::header::button_tooltip(
                                        secondary_button("chat-invite-btn", "Invite")
                                            .h(rems(2.05)),
                                        format!("Invite to {my_game}"),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invite_steam_friend(fid, cx);
                                    })),
                                )
                            })
                            .child(icon_btn("chat-close-btn", "close", 0.92).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.friends_panel.selected_friend = None;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(theme::hairline())
            .child(
                div()
                    .id("chat-messages-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.friends_panel.chat_scroll)
                    .px(rems(1.15))
                    .py(rems(1.0))
                    .flex()
                    .flex_col()
                    .gap(rems(0.65))
                    .when(messages.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .pt(rems(2.5))
                                .text_center()
                                .text_size(rems(TEXT_BODY))
                                .text_color(rgb(theme::TEXT_DIM))
                                .child(format!("No recent messages with {}", friend.display_name())),
                        )
                    })
                    .children(
                        messages
                            .iter()
                            .map(|msg| self.render_chat_bubble(msg, friend.in_game.as_ref(), cx)),
                    ),
            )
            .child(theme::hairline())
            .child(
                div()
                    .px(rems(1.0))
                    .py(rems(0.75))
                    .flex()
                    .items_center()
                    .gap(rems(0.55))
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "enter" && !ev.keystroke.modifiers.shift {
                            this.send_active_friend_message(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        input_container()
                            .flex_1()
                            .min_w_0()
                            .min_h(rems(2.9))
                            .px(rems(0.95))
                            .py(rems(0.48))
                            .when(input_active, |d| d.border_color(rgb(theme::ACCENT)))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.focus(&input_focus, cx);
                            })
                            .child(
                                text_input("friend-chat-input")
                                    .state(self.friends_panel.chat_input.downgrade())
                                    .placeholder("Write a message…")
                                    .placeholder_color(rgb(theme::TEXT_DIM))
                                    .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                                    .selection_color(rgb_to_hsla(rgba(theme::ACCENT_HOVER)))
                                    .caret_blink_interval_500ms()
                                    .w_full()
                                    .whitespace_nowrap()
                                    .text_size(rems(TEXT_BODY))
                                    .line_height(rems(1.65))
                                    .text_color(rgb(theme::TEXT_HI)),
                            ),
                    )
                    .child(
                        div()
                            .id("friend-chat-send")
                            .size(rems(2.7))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(0xf0f8f3))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(0xffffff)))
                            .child(icon("send").size(rems(1.1)).text_color(rgb(0x1a1c1e)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_active_friend_message(cx);
                            })),
                    ),
            )
    }

    fn render_chat_bubble(
        &self,
        msg: &ChatMessage,
        friend_game: Option<&FriendGame>,
        cx: &mut Context<Self>,
    ) -> Div {
        let time = format_time(msg.timestamp);
        if let Some(inv) = &msg.invite {
            let inv_id = inv.id.clone();
            let fid = inv.friend_id;
            let cover = self.steam_game_cover(inv.appid);
            let game_label = inv
                .game_name
                .clone()
                .unwrap_or_else(|| format!("Steam App {}", inv.appid));
            let active_invite = self.social.invites.iter().any(|i| i.id == inv_id);
            let can_join_card = !msg.outgoing
                && (active_invite
                    || friend_game
                        .is_some_and(|g| g.appid == inv.appid && g.is_joinable()));
            let subtitle = if msg.outgoing {
                "You invited to play"
            } else {
                "Invited you to play"
            };
            return div()
                .w_full()
                .flex()
                .flex_col()
                .when(msg.outgoing, |d| d.items_end())
                .when(!msg.outgoing, |d| d.items_start())
                .gap(rems(0.2))
                .child(
                    div()
                        .w_full()
                        .max_w(rems(25.5))
                        .p(rems(0.65))
                        .rounded(rems(0.95))
                        .bg(rgba(theme::INK_ELEVATED))
                        .flex()
                        .items_center()
                        .gap(rems(0.75))
                        .child(game_art_thumb(cover, 2.75, 3.7))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(rems(0.15))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(rems(TEXT_TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child(game_label),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(rems(TEXT_META))
                                        .text_color(rgb(theme::TEXT_DIM))
                                        .child(subtitle),
                                ),
                        )
                        .when(can_join_card, |d| {
                            d.child(
                                primary_join_button(("msg-join-inv", msg.id as usize), "Join")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.social.invites.iter().any(|i| i.id == inv_id) {
                                            this.accept_steam_invite(inv_id.clone(), cx);
                                        } else {
                                            this.join_steam_friend(fid, cx);
                                        }
                                    })),
                            )
                        }),
                )
                .when(!time.is_empty(), |d| {
                    d.child(
                        div()
                            .px(rems(0.2))
                            .text_size(rems(TEXT_META))
                            .text_color(rgb(theme::TEXT_DIM))
                            .child(time),
                    )
                });
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(rems(0.18))
            .when(msg.outgoing, |d| d.items_end())
            .when(!msg.outgoing, |d| d.items_start())
            .child(
                div()
                    .max_w(rems(24.))
                    .px(rems(0.85))
                    .py(rems(0.55))
                    .rounded(rems(0.9))
                    .bg(if msg.outgoing {
                        rgba(theme::ACCENT_SOFT)
                    } else {
                        rgba(theme::INK_ELEVATED)
                    })
                    .text_size(rems(TEXT_BODY))
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(msg.text.clone()),
            )
            .when(!time.is_empty(), |d| {
                d.child(
                    div()
                        .px(rems(0.2))
                        .text_size(rems(TEXT_META))
                        .text_color(rgb(theme::TEXT_DIM))
                        .child(time),
                )
            })
    }
}

fn section_heading(title: &str, count: usize) -> Div {
    div()
        .px(rems(0.55))
        .pt(rems(0.7))
        .pb(rems(0.2))
        .text_size(rems(TEXT_META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::TEXT_DIM))
        .child(format!("{title} · {count}"))
}
