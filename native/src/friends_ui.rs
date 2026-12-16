use crate::{
    Launcher,
    icons::icon,
    theme,
};
use chrono::{Local, TimeZone};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::steam::social::{
    ChatMessage, FriendInfo, GameInvite, PersonaState, SocialSnapshot,
};

const COLOR_IN_GAME: u32 = 0x7bd88f;
const COLOR_ONLINE: u32 = 0x66c0f4;
const COLOR_OFFLINE: u32 = 0x6f7d76;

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
    if timestamp == 0 {
        return String::new();
    }
    Local
        .timestamp_opt(timestamp as i64, 0)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
        .unwrap_or_default()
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
                .border_1()
                .border_color(rgba(0xffffff22))
                .into_any_element()
        } else {
            div()
                .size_full()
                .rounded_full()
                .bg(rgba(theme::INK_ELEVATED))
                .border_1()
                .border_color(rgba(0xffffff22))
                .flex()
                .items_center()
                .justify_center()
                .text_size(rems(size_rems * 0.42))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(initial)
                .into_any_element()
        })
        .child(
            div()
                .absolute()
                .right(px(-1.))
                .bottom(px(-1.))
                .size(rems(0.62))
                .rounded_full()
                .bg(rgb(dot_color))
                .border_2()
                .border_color(rgb(0x1b1d1f)),
        )
}

impl Launcher {
    pub(crate) fn toggle_friends(&mut self, cx: &mut Context<Self>) {
        self.friends_panel.open = !self.friends_panel.open;
        if self.friends_panel.open {
            self.menu = false;
            self.downloads_open = false;
            self.game_menu = None;
            self.friends_panel.error = None;
            self.backend.social_refresh();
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
                    Ok(()) => this.notify("Joining friend's game…", cx),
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
                    Ok(()) => this.notify("Joining invited game…", cx),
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
                    Ok(()) => this.notify("Game invite sent", cx),
                    Err(err) => this.friends_panel.error = Some(err),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn start_steam_silent(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self.friends_panel.busy = true;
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
                    Ok(()) => this.notify("Starting Steam in background…", cx),
                    Err(err) => this.friends_panel.error = Some(err),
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
    ) -> Div {
        let snap: &SocialSnapshot = &self.social;
        let selected_friend = self
            .friends_panel
            .selected_friend
            .and_then(|id| snap.friends.iter().find(|f| f.steam_id == id));
        let has_chat = selected_friend.is_some();
        let panel_width = if has_chat { 46. } else { 23.5 };
        let top_offset = self.header_state.bottom() + 0.55;
        let max_h = (self.viewport_height / self.zoom - top_offset - 1.2).clamp(22., 46.);

        let panel = theme::ink_panel()
            .id("friends-panel")
            .absolute()
            .top(rems(top_offset))
            .right(rems(1.1))
            .w(rems(panel_width))
            .h(rems(max_h))
            .rounded(rems(1.35))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.render_friends_header(snap, cx))
            .child(theme::hairline())
            .when_some(self.friends_panel.error.clone(), |d, err| {
                d.child(
                    div()
                        .px(rems(0.95))
                        .py(rems(0.5))
                        .bg(rgba(theme::DANGER_SOFT))
                        .text_size(rems(0.84))
                        .text_color(rgb(theme::DANGER))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.5))
                        .child(div().flex_1().child(err))
                        .child(
                            div()
                                .id("friends-err-close")
                                .cursor_pointer()
                                .px(rems(0.3))
                                .child("✕")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.friends_panel.error = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_friends_list_column(snap, has_chat, window, cx))
                    .when_some(selected_friend, |d, friend| {
                        d.child(div().w(px(1.)).h_full().bg(rgba(theme::HAIRLINE)))
                            .child(self.render_chat_column(snap, friend, window, cx))
                    }),
            );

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
            .unwrap_or_else(|| "Steam Friends".into());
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
            .px(rems(0.95))
            .py(rems(0.75))
            .gap(rems(0.5))
            .child(
                div()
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
                            .child(if let Some(me) = &snap.me {
                                avatar_badge(me.avatar_path.as_ref(), &me.name, dot, 2.2)
                            } else {
                                div()
                                    .size(rems(2.2))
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
                                            .text_size(rems(0.98))
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child(me_name),
                                    )
                                    .child(
                                        div()
                                            .id("friends-status-toggle")
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.3))
                                            .text_size(rems(0.78))
                                            .text_color(rgb(theme::TEXT_MID))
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
                                                } else if can_set_status {
                                                    format!("{} ▾", me_state.label())
                                                } else {
                                                    me_state.label().to_owned()
                                                }
                                            } else {
                                                "Disconnected".into()
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.25))
                            .child(
                                div()
                                    .id("friends-refresh-btn")
                                    .size(rems(1.9))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                    .child(icon("sync").size(rems(0.95)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backend.social_refresh();
                                        this.social = this.backend.social_snapshot();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("friends-close-btn")
                                    .size(rems(1.9))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                    .child(icon("close").size(rems(0.95)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.friends_panel.open = false;
                                        this.friends_panel.status_menu_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(self.friends_panel.status_menu_open && can_set_status, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.35))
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
                                    .py(rems(0.3))
                                    .rounded(rems(0.6))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(rems(0.3))
                                    .text_size(rems(0.76))
                                    .bg(if active {
                                        rgba(theme::ACCENT_SOFT)
                                    } else {
                                        rgba(theme::INK_ELEVATED)
                                    })
                                    .text_color(if active {
                                        rgb(theme::TEXT_HI)
                                    } else {
                                        rgb(theme::TEXT_MID)
                                    })
                                    .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                    .child(
                                        div()
                                            .size(rems(0.45))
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
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .h_full()
            .min_h_0()
            .when(split, |d| d.w(rems(22.5)).flex_none())
            .when(!split, |d| d.flex_1().min_w_0());

        if !snap.connected {
            return col.child(
                div()
                    .flex_1()
                    .p(rems(1.25))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(rems(0.75))
                    .child(icon("steam").size(rems(2.2)))
                    .child(
                        div()
                            .text_size(rems(0.95))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_HI))
                            .child("Steam Friends offline"),
                    )
                    .child(
                        div()
                            .text_size(rems(0.82))
                            .text_color(rgb(theme::TEXT_DIM))
                            .text_center()
                            .child(snap.error.clone().unwrap_or_else(|| {
                                "Start Steam silently in the background to see online friends, chat, and join games.".into()
                            })),
                    )
                    .when(snap.steam_available, |d| {
                        d.child(
                            div()
                                .id("friends-start-steam-btn")
                                .mt(rems(0.25))
                                .px(rems(1.0))
                                .py(rems(0.5))
                                .rounded_full()
                                .bg(rgb(theme::ACCENT))
                                .text_color(rgb(0x16181a))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(0.84))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(theme::ACCENT_HI)))
                                .child(if self.friends_panel.busy {
                                    "Starting Steam…"
                                } else {
                                    "Start Steam in background"
                                })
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
                .px(rems(0.75))
                .py(rems(0.55))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.45))
                        .px(rems(0.65))
                        .py(rems(0.32))
                        .rounded(rems(0.75))
                        .bg(if search_active {
                            rgba(0xffffff1f)
                        } else {
                            rgba(theme::INK_ELEVATED)
                        })
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.focus(&search_focus, cx);
                        })
                        .child(icon("search").size(rems(0.95)).text_color(rgb(theme::TEXT_DIM)))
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
                                .text_size(rems(0.86))
                                .line_height(rems(1.3))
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
                .px(rems(0.5))
                .pb(rems(0.65))
                .flex()
                .flex_col()
                .gap(rems(0.2))
                .when(!in_game.is_empty(), |d| {
                    d.child(section_heading("In Game", in_game.len()))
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
                            .pt(rems(0.55))
                            .pb(rems(0.2))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .text_size(rems(0.74))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_DIM))
                            .hover(|s| s.text_color(rgb(theme::TEXT_MID)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.friends_panel.show_offline = !this.friends_panel.show_offline;
                                cx.notify();
                            }))
                            .child(format!("OFFLINE · {}", offline.len()))
                            .child(if show_offline { "▾" } else { "▸" }),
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
                            .p(rems(1.2))
                            .text_center()
                            .text_size(rems(0.85))
                            .text_color(rgb(theme::TEXT_DIM))
                            .child("No Steam friends found"),
                    )
                }),
        )
    }

    fn render_invites_strip(&self, invites: &[GameInvite], cx: &mut Context<Self>) -> Div {
        div()
            .px(rems(0.75))
            .pt(rems(0.6))
            .flex()
            .flex_col()
            .gap(rems(0.4))
            .children(invites.iter().map(|inv| {
                let accept_id = inv.id.clone();
                let dismiss_id = inv.id.clone();
                let game_label = inv
                    .game_name
                    .clone()
                    .unwrap_or_else(|| format!("Steam App {}", inv.appid));
                div()
                    .rounded(rems(0.85))
                    .bg(rgba(theme::ACCENT_SOFT))
                    .border_1()
                    .border_color(rgba(theme::ACCENT_GLOW))
                    .px(rems(0.7))
                    .py(rems(0.55))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(0.84))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child(format!("{} invited you", inv.friend_name)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(0.76))
                                    .text_color(rgb(theme::TEXT_MID))
                                    .child(game_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.3))
                            .child(
                                div()
                                    .id(("accept-invite", inv.received_at as usize ^ inv.appid as usize))
                                    .px(rems(0.65))
                                    .py(rems(0.28))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT))
                                    .text_color(rgb(0x16181a))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(rems(0.76))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme::ACCENT_HI)))
                                    .child("Join")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.accept_steam_invite(accept_id.clone(), cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id(("dismiss-invite", inv.received_at as usize ^ inv.friend_id as usize))
                                    .size(rems(1.55))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_color(rgb(theme::TEXT_MID))
                                    .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                    .child("✕")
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
            .py(rems(0.45))
            .rounded(rems(0.8))
            .flex()
            .items_center()
            .gap(rems(0.6))
            .cursor_pointer()
            .bg(if selected {
                rgba(theme::INK_SUBTLE)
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
                2.25,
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
                            .gap(rems(0.35))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(0.88))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if friend.state == PersonaState::Offline && !in_game {
                                        rgb(theme::TEXT_DIM)
                                    } else {
                                        rgb(theme::TEXT_HI)
                                    })
                                    .child(friend.display_name().to_owned()),
                            )
                            .when(unread > 0 || friend.has_offline_messages, |d| {
                                d.child(
                                    div()
                                        .px(rems(0.35))
                                        .py(rems(0.05))
                                        .rounded_full()
                                        .bg(rgb(theme::ACCENT))
                                        .text_color(rgb(0x16181a))
                                        .text_size(rems(0.68))
                                        .font_weight(FontWeight::BOLD)
                                        .child(if unread > 0 {
                                            unread.to_string()
                                        } else {
                                            "•".into()
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(rems(0.75))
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
                    div()
                        .id(("join-friend", fid as usize))
                        .px(rems(0.55))
                        .py(rems(0.24))
                        .rounded_full()
                        .bg(rgba(theme::ACCENT_SOFT))
                        .border_1()
                        .border_color(rgba(theme::ACCENT_GLOW))
                        .text_size(rems(0.74))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::ACCENT_HI))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(theme::ACCENT_HOVER)))
                        .child("Join")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.join_steam_friend(fid, cx);
                        })),
                )
            })
            .when(can_invite && friend.state.is_online(), |d| {
                d.child(
                    div()
                        .id(("invite-friend", fid as usize))
                        .size(rems(1.7))
                        .rounded_full()
                        .bg(rgba(theme::INK_ELEVATED))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                        .child(icon("user-plus").size(rems(0.88)).text_color(rgb(theme::TEXT_HI)))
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
                    .px(rems(0.85))
                    .py(rems(0.6))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .min_w_0()
                            .flex_1()
                            .child(avatar_badge(
                                friend.avatar_path.as_ref(),
                                friend.display_name(),
                                status_color(friend.state, in_game),
                                1.95,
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
                                            .text_size(rems(0.9))
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child(friend.display_name().to_owned()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(rems(0.74))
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
                                    div()
                                        .id("chat-join-btn")
                                        .px(rems(0.65))
                                        .py(rems(0.28))
                                        .rounded_full()
                                        .bg(rgb(theme::ACCENT))
                                        .text_color(rgb(0x16181a))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(rems(0.76))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(theme::ACCENT_HI)))
                                        .child("Join Game")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.join_steam_friend(fid, cx);
                                        })),
                                )
                            })
                            .when(can_invite, |d| {
                                d.child(
                                    div()
                                        .id("chat-invite-btn")
                                        .px(rems(0.6))
                                        .py(rems(0.28))
                                        .rounded_full()
                                        .bg(rgba(theme::INK_ELEVATED))
                                        .text_color(rgb(theme::TEXT_HI))
                                        .text_size(rems(0.76))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                        .child("Invite")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invite_steam_friend(fid, cx);
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .id("chat-close-btn")
                                    .size(rems(1.7))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                    .child(icon("close").size(rems(0.88)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.friends_panel.selected_friend = None;
                                        cx.notify();
                                    })),
                            ),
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
                    .p(rems(0.75))
                    .flex()
                    .flex_col()
                    .gap(rems(0.45))
                    .when(messages.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .pt(rems(2.5))
                                .text_center()
                                .text_size(rems(0.84))
                                .text_color(rgb(theme::TEXT_DIM))
                                .child(format!(
                                    "Send a message to {} without opening Steam",
                                    friend.display_name()
                                )),
                        )
                    })
                    .children(messages.iter().map(|msg| self.render_chat_bubble(msg, cx))),
            )
            .child(theme::hairline())
            .child(
                div()
                    .p(rems(0.65))
                    .flex()
                    .items_center()
                    .gap(rems(0.45))
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "enter" && !ev.keystroke.modifiers.shift {
                            this.send_active_friend_message(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(rems(0.75))
                            .py(rems(0.42))
                            .rounded(rems(0.85))
                            .bg(if input_active {
                                rgba(0xffffff1f)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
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
                                    .text_size(rems(0.88))
                                    .line_height(rems(1.35))
                                    .text_color(rgb(theme::TEXT_HI)),
                            ),
                    )
                    .child(
                        div()
                            .id("friend-chat-send")
                            .size(rems(2.15))
                            .rounded_full()
                            .bg(rgb(theme::ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme::ACCENT_HI)))
                            .child(icon("send").size(rems(0.95)).text_color(rgb(0x16181a)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_active_friend_message(cx);
                            })),
                    ),
            )
    }

    fn render_chat_bubble(&self, msg: &ChatMessage, cx: &mut Context<Self>) -> Div {
        let time = format_time(msg.timestamp);
        div()
            .w_full()
            .flex()
            .when(msg.outgoing, |d| d.justify_end())
            .when(!msg.outgoing, |d| d.justify_start())
            .child(
                div()
                    .max_w(rems(18.))
                    .px(rems(0.75))
                    .py(rems(0.48))
                    .rounded(rems(0.9))
                    .bg(if msg.outgoing {
                        rgba(theme::ACCENT_SOFT)
                    } else {
                        rgba(theme::INK_ELEVATED)
                    })
                    .border_1()
                    .border_color(if msg.outgoing {
                        rgba(theme::ACCENT_GLOW)
                    } else {
                        rgba(theme::HAIRLINE)
                    })
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .child(if let Some(inv) = &msg.invite {
                        let inv_id = inv.id.clone();
                        let fid = inv.friend_id;
                        let game_label = inv
                            .game_name
                            .clone()
                            .unwrap_or_else(|| format!("Steam App {}", inv.appid));
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.35))
                            .child(
                                div()
                                    .text_size(rems(0.84))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child(format!("Game Invite · {game_label}")),
                            )
                            .child(
                                div()
                                    .id(("msg-join-inv", msg.id as usize))
                                    .self_start()
                                    .px(rems(0.7))
                                    .py(rems(0.26))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT))
                                    .text_color(rgb(0x16181a))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(rems(0.76))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme::ACCENT_HI)))
                                    .child("Join Game")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.social.invites.iter().any(|i| i.id == inv_id) {
                                            this.accept_steam_invite(inv_id.clone(), cx);
                                        } else {
                                            this.join_steam_friend(fid, cx);
                                        }
                                    })),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_size(rems(0.86))
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(msg.text.clone())
                            .into_any_element()
                    })
                    .when(!time.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(rems(0.68))
                                .text_color(rgb(theme::TEXT_DIM))
                                .when(msg.outgoing, |d| d.self_end())
                                .child(time),
                        )
                    }),
            )
    }
}

fn section_heading(title: &str, count: usize) -> Div {
    div()
        .px(rems(0.55))
        .pt(rems(0.45))
        .pb(rems(0.18))
        .text_size(rems(0.72))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_DIM))
        .child(format!("{} · {}", title.to_uppercase(), count))
}
