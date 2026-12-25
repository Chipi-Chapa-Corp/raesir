use crate::{
    Launcher,
    artwork::HeroImages,
    console::glyphs::glyph_badge,
    gamepad::{GlyphFamily, Pad},
    header::{BAR_HEIGHT, pill},
    icons::icon,
    theme,
};
use gpui::{prelude::*, *};
use raesir_backend::overlay::system::{NetworkStatus, PowerAction, SystemStatus, run_power_action};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeckShelf {
    #[default]
    Home,
    Library,
    Installed,
    Store,
}

impl DeckShelf {
    pub const ALL: [Self; 4] = [Self::Home, Self::Library, Self::Installed, Self::Store];

    pub fn step(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let idx = Self::ALL.iter().position(|&s| s == self).unwrap_or(0) as isize;
        Self::ALL[(idx + delta).rem_euclid(len) as usize]
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Library => "all",
            Self::Installed => "installed",
            Self::Store => "shopping-cart-symbolic",
        }
    }
}

#[derive(Default)]
pub struct DeckState {
    pub shelf: DeckShelf,
    pub home_index: usize,
    pub hero_cache: HashMap<String, HeroImages>,
    pub hero_pending: HashSet<String>,
    pub menu_open: bool,
    pub menu_focus: usize,
    pub qam_open: bool,
    pub qam_focus: usize,
    pub qam_fps_index: usize,
    pub qam_mangohud_hidden: bool,
    pub qam_audio: Option<raesir_backend::overlay::audio::AudioState>,
    pub power_confirm: Option<PowerAction>,
    pub system_status: SystemStatus,
    pub status_task: Option<Task<()>>,
}

impl DeckState {
    pub fn clear_textures(&mut self, window: &mut Window) {
        for (_, images) in self.hero_cache.drain() {
            if let Some(hero) = images.hero {
                let _ = window.drop_image(hero);
            }
            if let Some(logo) = images.logo {
                let _ = window.drop_image(logo);
            }
        }
        self.hero_pending.clear();
    }
}

const DECK_MENU_ITEMS: [(&str, &str); 7] = [
    ("home", "Home"),
    ("all", "Library"),
    ("install", "Downloads"),
    ("users", "Friends"),
    ("trending", "Stats"),
    ("wifi", "LAN Share"),
    ("menu", "Settings"),
];

const POWER_ACTIONS: [(PowerAction, &str); 4] = [
    (PowerAction::Sleep, "moon"),
    (PowerAction::DesktopMode, "monitor"),
    (PowerAction::Reboot, "rotate-cw"),
    (PowerAction::Shutdown, "power"),
];

impl Launcher {
    pub(crate) fn start_deck_status_polling(&mut self, cx: &mut Context<Self>) {
        if self.deck.status_task.is_some() {
            return;
        }
        self.deck.status_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let status = cx
                    .background_executor()
                    .spawn(async { raesir_backend::overlay::system::read_system_status() })
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        if this.deck.system_status != status {
                            this.deck.system_status = status;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
            }
        }));
    }

    pub(crate) fn set_deck_shelf(&mut self, shelf: DeckShelf, cx: &mut Context<Self>) {
        self.deck.shelf = shelf;
        self.deck.menu_open = false;
        self.deck.power_confirm = None;
        match shelf {
            DeckShelf::Home => {
                self.access = 0;
                self.status = 0;
            }
            DeckShelf::Library => {
                self.access = 0;
                self.status = 0;
            }
            DeckShelf::Installed => {
                self.access = 0;
                self.status = 1;
            }
            DeckShelf::Store => {
                self.access = 3;
                self.status = 0;
                self.os = 0;
            }
        }
        self.filter(cx);
    }

    pub(crate) fn deck_home_games(&self) -> Vec<usize> {
        let mut installed: Vec<usize> = self
            .games
            .iter()
            .enumerate()
            .filter(|(_, g)| raesir_backend::catalog::local(&g.source.installations))
            .map(|(i, _)| i)
            .collect();
        if installed.is_empty() {
            installed = self.visible.iter().copied().take(8).collect();
        }
        installed.sort_by(|&a, &b| {
            let ga = &self.games[a].source;
            let gb = &self.games[b].source;
            let ha = ga.steam_play_history.unwrap_or_default();
            let hb = gb.steam_play_history.unwrap_or_default();
            hb.last_played
                .unwrap_or_default()
                .cmp(&ha.last_played.unwrap_or_default())
                .then_with(|| {
                    let pa = self
                        .backend
                        .local_playtime_seconds(&ga.key)
                        .max(u64::from(ha.minutes_played.unwrap_or_default()) * 60);
                    let pb = self
                        .backend
                        .local_playtime_seconds(&gb.key)
                        .max(u64::from(hb.minutes_played.unwrap_or_default()) * 60);
                    pb.cmp(&pa)
                })
                .then_with(|| ga.title.to_lowercase().cmp(&gb.title.to_lowercase()))
        });
        installed.truncate(8);
        installed
    }

    pub(crate) fn request_deck_hero(&mut self, game_idx: usize, cx: &mut Context<Self>) {
        let Some(game) = self.games.get(game_idx) else {
            return;
        };
        let key = game.source.key.clone();
        if self.deck.hero_cache.contains_key(&key) || !self.deck.hero_pending.insert(key.clone()) {
            return;
        }
        let backend = self.backend.clone();
        let source = game.source.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { crate::artwork::load_hero(&backend, &source) })
                .await;
            this.update(cx, |this, cx| {
                this.deck.hero_pending.remove(&key);
                this.deck.hero_cache.insert(key, loaded);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn on_deck_home_pad(
        &mut self,
        pad: Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = self.deck_home_games();
        let count = home.len();
        if count > 0 {
            self.deck.home_index = self.deck.home_index.min(count - 1);
        }
        match pad {
            Pad::Left if count > 0 => {
                self.deck.home_index = if self.deck.home_index == 0 {
                    count - 1
                } else {
                    self.deck.home_index - 1
                };
                cx.notify();
            }
            Pad::Right if count > 0 => {
                self.deck.home_index = (self.deck.home_index + 1) % count;
                cx.notify();
            }
            Pad::Down => {
                self.set_deck_shelf(DeckShelf::Library, cx);
            }
            Pad::LB => {
                self.set_deck_shelf(self.deck.shelf.step(-1), cx);
            }
            Pad::RB => {
                self.set_deck_shelf(self.deck.shelf.step(1), cx);
            }
            Pad::A => {
                if let Some(&idx) = home.get(self.deck.home_index)
                    && let Some(game) = self.games.get(idx)
                {
                    let key = game.source.key.clone();
                    if raesir_backend::catalog::local(&game.source.installations)
                        && game.source.launch.is_some()
                    {
                        self.action(key, "launch", cx);
                    } else {
                        self.open_details(&key, cx);
                    }
                }
            }
            Pad::X | Pad::RT => {
                if let Some(&idx) = home.get(self.deck.home_index)
                    && let Some(game) = self.games.get(idx)
                {
                    let key = game.source.key.clone();
                    self.open_details(&key, cx);
                }
            }
            Pad::Y => {
                self.set_deck_shelf(DeckShelf::Library, cx);
                self.open_pad_search(window, cx);
            }
            Pad::Start => {
                self.deck.menu_open = true;
                self.deck.menu_focus = 0;
                self.deck.power_confirm = None;
                cx.notify();
            }
            Pad::Select => {
                self.toggle_overlay_window(cx);
            }
            _ => {}
        }
    }

    pub(crate) fn on_deck_menu_pad(
        &mut self,
        pad: Pad,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_running = self.active_running_game().is_some();
        let total = usize::from(has_running) + DECK_MENU_ITEMS.len() + POWER_ACTIONS.len();
        if let Some(action) = self.deck.power_confirm {
            match pad {
                Pad::A => {
                    self.deck.power_confirm = None;
                    self.trigger_power_action(action, cx);
                }
                Pad::B | Pad::Start => {
                    self.deck.power_confirm = None;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        match pad {
            Pad::Up | Pad::Left => {
                self.deck.menu_focus = if self.deck.menu_focus == 0 {
                    total - 1
                } else {
                    self.deck.menu_focus - 1
                };
                cx.notify();
            }
            Pad::Down | Pad::Right => {
                self.deck.menu_focus = (self.deck.menu_focus + 1) % total;
                cx.notify();
            }
            Pad::B | Pad::Start => {
                self.deck.menu_open = false;
                cx.notify();
            }
            Pad::A => {
                let mut idx = self.deck.menu_focus;
                if has_running {
                    if idx == 0 {
                        if let Some((game, _)) = self.active_running_game() {
                            self.quit_running_game(game.key.clone(), cx);
                        }
                        self.deck.menu_open = false;
                        cx.notify();
                        return;
                    }
                    idx -= 1;
                }
                if idx < DECK_MENU_ITEMS.len() {
                    self.deck.menu_open = false;
                    match idx {
                        0 => self.set_deck_shelf(DeckShelf::Home, cx),
                        1 => self.set_deck_shelf(DeckShelf::Library, cx),
                        2 => {
                            self.toggle_downloads(cx);
                            if self.downloads_open {
                                self.desktop_pad.enter_downloads();
                            }
                        }
                        3 => self.toggle_friends(cx),
                        4 => self.open_statistics(cx),
                        5 => self.open_lan_share_modal(cx),
                        6 => {
                            self.menu = true;
                            self.desktop_pad.enter_settings();
                            cx.notify();
                        }
                        _ => {}
                    }
                } else {
                    let p_idx = idx - DECK_MENU_ITEMS.len();
                    if let Some(&(action, _)) = POWER_ACTIONS.get(p_idx) {
                        self.request_power_action(action, cx);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn request_power_action(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        if matches!(action, PowerAction::Reboot | PowerAction::Shutdown)
            && self.deck.power_confirm != Some(action)
        {
            self.deck.power_confirm = Some(action);
            cx.notify();
            return;
        }
        self.deck.power_confirm = None;
        self.trigger_power_action(action, cx);
    }

    fn trigger_power_action(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        self.deck.menu_open = false;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { run_power_action(action) })
                .await;
            if let Err(err) = res {
                this.update(cx, |this, cx| {
                    this.notice(err, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn render_deck_home(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let home_indices = self.deck_home_games();
        if !home_indices.is_empty() {
            self.deck.home_index = self.deck.home_index.min(home_indices.len() - 1);
        }
        for &idx in &home_indices {
            crate::artwork::request(self, idx, cx);
            crate::compatibility::request(self, idx, cx);
        }
        let focused_idx = home_indices.get(self.deck.home_index).copied();
        if let Some(idx) = focused_idx {
            self.request_deck_hero(idx, cx);
        }

        let focused_game = focused_idx.and_then(|idx| self.games.get(idx));
        let focused_key = focused_game.map(|g| g.source.key.clone());
        let focused_title = focused_game
            .map(|g| g.title.clone())
            .unwrap_or_default();
        let focused_hours = focused_game
            .map(|g| {
                let steam_secs = u64::from(
                    g.source
                        .steam_play_history
                        .and_then(|h| h.minutes_played)
                        .unwrap_or_default(),
                ) * 60;
                self.backend
                    .local_playtime_seconds(&g.source.key)
                    .max(steam_secs)
            })
            .filter(|&secs| secs >= 60)
            .map(|secs| {
                let hours = secs as f64 / 3600.0;
                if hours >= 10.0 {
                    format!("{:.0}h", hours)
                } else {
                    format!("{:.1}h", hours)
                }
            });
        let hero_images = focused_key
            .as_deref()
            .and_then(|key| self.deck.hero_cache.get(key))
            .cloned()
            .unwrap_or_default();
        let fallback_backdrop = focused_key
            .as_deref()
            .and_then(|key| self.artwork_cache.peek(key))
            .map(|ready| ready.background);

        let viewport_w = f32::from(window.viewport_size().width);
        let zoom = self.zoom.max(12.);
        let rail_slots = 5_usize;
        let window_start = if home_indices.len() <= rail_slots {
            0
        } else {
            self.deck
                .home_index
                .saturating_sub(rail_slots / 2)
                .min(home_indices.len() - rail_slots)
        };
        let visible_rail: Vec<(usize, usize)> = home_indices
            .iter()
            .enumerate()
            .skip(window_start)
            .take(rail_slots)
            .map(|(pos, &idx)| (pos, idx))
            .collect();

        let usable_rems = (viewport_w / zoom - 3.2).max(36.);
        let card_w = ((usable_rems - 4.0) / 5.15).clamp(8.5, 16.5);
        let focused_w = card_w * 1.15;

        let hero_layer = if let Some(hero) = hero_images.hero {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(rems(36.))
                .overflow_hidden()
                .child(img(hero).size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    90.,
                    linear_color_stop(rgba(0x07080ad6), 0.),
                    linear_color_stop(rgba(0x07080a18), 1.),
                )))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0x07080a44), 0.),
                    linear_color_stop(rgba(0x07080aff), 1.),
                )))
        } else if let Some(bg) = fallback_backdrop {
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .child(img(bg).size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(rgba(0x07080a99)))
        } else {
            div().absolute().inset_0().bg(rgb(0x07080a))
        };

        let mut hero_pills = div().flex().items_center().gap(rems(0.65));
        if let Some(key) = focused_key.clone() {
            let launch_key = key.clone();
            let details_key = key.clone();
            let mods_key = key.clone();
            let is_installed = focused_game
                .is_some_and(|g| raesir_backend::catalog::local(&g.source.installations));
            let can_mods = focused_game
                .is_some_and(|g| raesir_backend::mods::can_browse_mods(&g.source));
            let play_label = if is_installed { "Play" } else { "Open" };
            hero_pills = hero_pills
                .child(
                    div()
                        .id("deck-home-play")
                        .h(rems(3.1))
                        .px(rems(1.5))
                        .rounded_full()
                        .bg(rgb(theme::TEXT_HI))
                        .text_color(rgb(0x141618))
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .font_weight(FontWeight::BOLD)
                        .shadow(theme::floating_shadow())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(rems(0.5))
                        .child(icon("play").size(rems(1.2)).text_color(rgb(0x141618)))
                        .child(play_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_installed {
                                this.action(launch_key.clone(), "launch", cx);
                            } else {
                                this.open_details(&launch_key, cx);
                            }
                        })),
                )
                .when(can_mods, |d| {
                    d.child(
                        pill()
                            .id("deck-home-mods")
                            .h(rems(3.1))
                            .px(rems(0.95))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
                            .gap(rems(0.5))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .child(icon("mods").size(rems(1.25)))
                            .child("Mods")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_mods(&mods_key, window, cx);
                            })),
                    )
                })
                .child(
                    pill()
                        .id("deck-home-details")
                        .h(rems(3.1))
                        .px(rems(0.85))
                        .gap(rems(0.45))
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .child("Details")
                        .child(glyph_badge(self.gamepad_family, Pad::X))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_details(&details_key, cx);
                        })),
                )
                .when_some(focused_hours, |d, hours| {
                    d.child(
                        pill()
                            .h(rems(3.1))
                            .px(rems(1.0))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_MID))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(hours),
                    )
                });
        }

        let rail = div()
            .w_full()
            .flex()
            .items_end()
            .justify_between()
            .gap(rems(1.0))
            .children(visible_rail.into_iter().map(|(pos, idx)| {
                let is_focused = pos == self.deck.home_index;
                let game = &self.games[idx];
                let poster = game.poster.clone().or_else(|| game.card_poster.clone());
                let store_icon = game.source.store.as_str();
                let compat = self
                    .compatibility
                    .status(&game.source, &game.title, self.show_linux_compatibility())
                    .and_then(|s| s.badge);
                let w = if is_focused { focused_w } else { card_w };
                let h = w * crate::CARD_POSTER_RATIO;
                let card_key = game.source.key.clone();
                let title = game.title.clone();
                div()
                    .id(("deck-rail", idx))
                    .relative()
                    .w(rems(w))
                    .h(rems(h))
                    .flex_none()
                    .rounded(rems(1.05))
                    .overflow_hidden()
                    .bg(rgb(0x141618))
                    .cursor_pointer()
                    .when(!is_focused, |d| d.opacity(0.76))
                    .when(is_focused, |d| {
                        d.mb(rems(0.45)).shadow(theme::floating_shadow())
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.deck.home_index == pos {
                            this.open_details(&card_key, cx);
                        } else {
                            this.deck.home_index = pos;
                            cx.notify();
                        }
                    }))
                    .child(match poster {
                        Some(image) => img(image)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .rounded(rems(1.05))
                            .into_any_element(),
                        None => div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p(rems(0.8))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_MID))
                            .child(title)
                            .into_any_element(),
                    })
                    .child(
                        div()
                            .absolute()
                            .top(rems(0.55))
                            .left(rems(0.55))
                            .flex()
                            .gap(rems(0.35))
                            .child(
                                div()
                                    .size(rems(1.8))
                                    .rounded_full()
                                    .bg(rgba(0x0a0b0db8))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(store_badge_icon(store_icon)).size(rems(1.05))),
                            )
                            .when_some(compat, |d, badge| {
                                d.child(
                                    div()
                                        .size(rems(1.8))
                                        .rounded_full()
                                        .bg(rgba(0x0a0b0db8))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(badge.icon().size(rems(1.05))),
                                )
                            }),
                    )
                    .when(is_focused, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(rems(w * 0.2))
                                .right(rems(w * 0.2))
                                .h(px(3.5))
                                .rounded_full()
                                .bg(rgb(theme::ACCENT))
                                .shadow(theme::accent_glow(10.)),
                        )
                    })
            }));

        div()
            .absolute()
            .inset_0()
            .bg(rgb(0x07080a))
            .child(hero_layer)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .pt(rems(5.6))
                    .pb(rems(1.5))
                    .px(rems(1.6))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.9))
                            .max_w(rems(36.))
                            .child(if let Some(logo) = hero_images.logo {
                                let (w, h) = logo_rems(&logo, 28., 5.6);
                                div()
                                    .flex()
                                    .items_end()
                                    .child(
                                        img(logo)
                                            .w(rems(w))
                                            .h(rems(h))
                                            .object_fit(ObjectFit::Contain),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .text_size(rems(2.3))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child(focused_title)
                                    .into_any_element()
                            })
                            .child(hero_pills),
                    )
                    .child(rail),
            )
    }

    pub(crate) fn toggle_deck_qam(&mut self, cx: &mut Context<Self>) {
        self.deck.qam_open = !self.deck.qam_open;
        if self.deck.qam_open {
            self.deck.menu_open = false;
            self.deck.qam_focus = 0;
            cx.spawn(async move |this, cx| {
                let (sys, audio) = cx
                    .background_executor()
                    .spawn(async {
                        (
                            raesir_backend::overlay::system::read_system_status(),
                            raesir_backend::overlay::audio::read(&[]),
                        )
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.deck.system_status = sys;
                    this.deck.qam_audio = audio;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn on_deck_qam_pad(
        &mut self,
        pad: Pad,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_brightness = self.deck.system_status.brightness_percent.is_some();
        let has_audio = self.deck.qam_audio.is_some();
        let mut rows: Vec<&'static str> =
            vec!["airplane", "offline", "wifi", "bluetooth", "lan_share"];
        if has_brightness {
            rows.push("brightness");
        }
        #[cfg(target_os = "linux")]
        {
            rows.push("fps");
            rows.push("mangohud");
        }
        if has_audio {
            rows.push("volume");
            rows.push("mic");
        }
        rows.push("replay");
        rows.push("screenshot");
        let count = rows.len().max(1);
        let cur = self.deck.qam_focus.min(count - 1);
        match pad {
            Pad::Up => {
                self.deck.qam_focus = if cur == 0 { count - 1 } else { cur - 1 };
                cx.notify();
            }
            Pad::Down => {
                self.deck.qam_focus = (cur + 1) % count;
                cx.notify();
            }
            Pad::B | Pad::Select => {
                self.deck.qam_open = false;
                cx.notify();
            }
            Pad::Left | Pad::Right => {
                let delta: i32 = if pad == Pad::Left { -1 } else { 1 };
                match rows[cur] {
                    "brightness" => {
                        if let Some(pct) = self.deck.system_status.brightness_percent {
                            let next = (pct as i32 + delta * 10).clamp(5, 100) as u8;
                            self.deck.system_status.brightness_percent = Some(next);
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = raesir_backend::overlay::system::set_brightness_percent(next);
                                })
                                .detach();
                            cx.notify();
                        }
                    }
                    #[cfg(target_os = "linux")]
                    "fps" => {
                        let presets = raesir_backend::overlay::linux_tools::FPS_LIMIT_PRESETS;
                        let next = (self.deck.qam_fps_index as i32 + delta)
                            .clamp(0, presets.len() as i32 - 1) as usize;
                        self.deck.qam_fps_index = next;
                        let limit = presets[next];
                        let hidden = self.deck.qam_mangohud_hidden;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::linux_tools::set_live_fps_limit(
                                    &[],
                                    limit,
                                    hidden,
                                );
                            })
                            .detach();
                        cx.notify();
                    }
                    "volume" => {
                        if let Some(audio) = self.deck.qam_audio.as_mut() {
                            let next = (audio.volume as i32 + delta * 5).clamp(0, 100) as u16;
                            audio.volume = next;
                            cx.background_executor()
                                .spawn(async move {
                                    raesir_backend::overlay::audio::set_master_volume(next);
                                })
                                .detach();
                            cx.notify();
                        }
                    }
                    _ => {}
                }
            }
            Pad::A => match rows[cur] {
                "airplane" => {
                    let enabling = !self.deck.system_status.airplane_mode;
                    self.deck.system_status.airplane_mode = enabling;
                    if enabling {
                        self.deck.system_status.network = NetworkStatus::Offline;
                        self.deck.system_status.wifi_connected = false;
                        self.deck.system_status.bluetooth_powered = Some(false);
                    }
                    cx.background_executor()
                        .spawn(async move {
                            let _ = raesir_backend::overlay::system::toggle_airplane_mode(enabling);
                        })
                        .detach();
                    cx.notify();
                }
                "offline" => {
                    let going_offline = self.deck.system_status.network != NetworkStatus::Offline;
                    self.deck.system_status.network = if going_offline {
                        NetworkStatus::Offline
                    } else {
                        NetworkStatus::Wifi
                    };
                    self.deck.system_status.wifi_connected = !going_offline;
                    cx.background_executor()
                        .spawn(async move {
                            let _ = raesir_backend::overlay::system::toggle_offline_mode(
                                going_offline,
                            );
                        })
                        .detach();
                    cx.notify();
                }
                "wifi" => {
                    let target = !self.deck.system_status.wifi_connected;
                    self.deck.system_status.wifi_connected = target;
                    self.deck.system_status.network = if target {
                        NetworkStatus::Wifi
                    } else {
                        NetworkStatus::Offline
                    };
                    cx.background_executor()
                        .spawn(async move {
                            let _ = raesir_backend::overlay::system::toggle_wifi(target);
                        })
                        .detach();
                    cx.notify();
                }
                "bluetooth" => {
                    let target = !self.deck.system_status.bluetooth_powered.unwrap_or(false);
                    self.deck.system_status.bluetooth_powered = Some(target);
                    cx.background_executor()
                        .spawn(async move {
                            let _ = raesir_backend::overlay::system::toggle_bluetooth(target);
                        })
                        .detach();
                    cx.notify();
                }
                "lan_share" => {
                    self.toggle_lan_share(cx);
                }
                #[cfg(target_os = "linux")]
                "mangohud" => {
                    self.deck.qam_mangohud_hidden = !self.deck.qam_mangohud_hidden;
                    let hidden = self.deck.qam_mangohud_hidden;
                    let limit = raesir_backend::overlay::linux_tools::FPS_LIMIT_PRESETS
                        [self.deck.qam_fps_index];
                    cx.background_executor()
                        .spawn(async move {
                            let _ = raesir_backend::overlay::linux_tools::set_mangohud_override(
                                Some(&raesir_backend::overlay::linux_tools::MangoHudOverride {
                                    hidden,
                                    fps_limit: (limit > 0).then_some(limit),
                                }),
                            );
                        })
                        .detach();
                    cx.notify();
                }
                "mic" => {
                    if let Some(audio) = self.deck.qam_audio.as_mut() {
                        let next = !audio.mic_muted.unwrap_or(false);
                        audio.mic_muted = Some(next);
                        cx.background_executor()
                            .spawn(async move {
                                raesir_backend::overlay::audio::set_mic_muted(next);
                            })
                            .detach();
                        cx.notify();
                    }
                }
                "replay" => {
                    self.deck.qam_open = false;
                    self.trigger_save_replay(cx);
                }
                "screenshot" => {
                    self.deck.qam_open = false;
                    self.trigger_screenshot(cx);
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub(crate) fn render_deck_qam(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sys = &self.deck.system_status;
        let focus = self.deck.qam_focus;
        let mut slot = 0usize;
        let mut next_focused = || {
            let hit = focus == slot;
            slot += 1;
            hit
        };
        let row_box = |id: &'static str, focused: bool| {
            div()
                .id(id)
                .w_full()
                .rounded(rems(0.95))
                .px(rems(0.85))
                .py(rems(0.65))
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.6))
                .cursor_pointer()
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .bg(if focused {
                    rgba(theme::FOCUSED)
                } else {
                    rgba(theme::INK_ELEVATED)
                })
                };

        let airplane_focused = next_focused();
        let offline_focused = next_focused();
        let wifi_focused = next_focused();
        let bt_focused = next_focused();
        let lan_focused = next_focused();
        let bright_focused = sys.brightness_percent.map(|pct| (pct, next_focused()));
        #[cfg(target_os = "linux")]
        let fps_focused = next_focused();
        #[cfg(target_os = "linux")]
        let mh_focused = next_focused();
        let audio_rows = self.deck.qam_audio.as_ref().map(|a| {
            let v_f = next_focused();
            let m_f = next_focused();
            (a.volume, a.mic_muted.unwrap_or(false), v_f, m_f)
        });
        let replay_focused = next_focused();
        let shot_focused = next_focused();

        let airplane_on = sys.airplane_mode;
        let offline_on = sys.network == NetworkStatus::Offline;
        let wifi_on = sys.wifi_connected;
        let bt_on = sys.bluetooth_powered.unwrap_or(false);
        let lan_status = self.backend.lan_share_status();
        let lan_on = lan_status.running;
        let lan_addr = lan_status
            .urls
            .first()
            .map(|u| u.trim_start_matches("http://").to_owned());

        let panel = theme::ink_panel()
            .absolute()
            .top(rems(4.3))
            .bottom(rems(1.1))
            .right(rems(1.1))
            .w(rems(22.5))
            .rounded(rems(1.5))
            .p(rems(1.0))
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(rems(0.25))
                    .pb(rems(0.15))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(icon("gauge").size(rems(1.2)).text_color(rgb(theme::ACCENT)))
                            .child(
                                div()
                                    .text_size(rems(1.25))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child("Quick Access"),
                            ),
                    )
                    .child(
                        div()
                            .id("deck-qam-close")
                            .cursor_pointer()
                            .child(glyph_badge(self.gamepad_family, Pad::B))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                row_box("deck-qam-airplane", airplane_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("plane").size(rems(1.2)))
                            .child("Airplane Mode"),
                    )
                    .child(theme::filament_switch(airplane_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let enabling = !this.deck.system_status.airplane_mode;
                        this.deck.system_status.airplane_mode = enabling;
                        if enabling {
                            this.deck.system_status.network = NetworkStatus::Offline;
                            this.deck.system_status.wifi_connected = false;
                            this.deck.system_status.bluetooth_powered = Some(false);
                        }
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_airplane_mode(
                                    enabling,
                                );
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-offline", offline_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("wifi-off").size(rems(1.2)))
                            .child("Offline Mode"),
                    )
                    .child(theme::filament_switch(offline_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let going_offline =
                            this.deck.system_status.network != NetworkStatus::Offline;
                        this.deck.system_status.network = if going_offline {
                            NetworkStatus::Offline
                        } else {
                            NetworkStatus::Wifi
                        };
                        this.deck.system_status.wifi_connected = !going_offline;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_offline_mode(
                                    going_offline,
                                );
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-wifi", wifi_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("wifi").size(rems(1.2)))
                            .child("Wi-Fi"),
                    )
                    .child(theme::filament_switch(wifi_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let target = !this.deck.system_status.wifi_connected;
                        this.deck.system_status.wifi_connected = target;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_wifi(target);
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-bt", bt_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("bluetooth").size(rems(1.2)))
                            .child("Bluetooth"),
                    )
                    .child(theme::filament_switch(bt_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let target = !this.deck.system_status.bluetooth_powered.unwrap_or(false);
                        this.deck.system_status.bluetooth_powered = Some(target);
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_bluetooth(target);
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-lan-share", lan_focused)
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
                                    .gap(rems(0.55))
                                    .child(icon("cloud").size(rems(1.2)).when(lan_on, |i| {
                                        i.text_color(rgb(0x8be0b0))
                                    }))
                                    .child("LAN Share"),
                            )
                            .when_some(lan_addr, |d, addr| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .text_color(rgb(0x8be0b0))
                                        .child(addr),
                                )
                            }),
                    )
                    .child(theme::filament_switch(lan_on, true))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_lan_share(cx);
                    })),
            )
            .when_some(bright_focused, |d, (pct, focused)| {
                d.child(
                    row_box("deck-qam-brightness", focused)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.55))
                                .child(icon("sun").size(rems(1.2)))
                                .child("Brightness"),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(format!("{pct}%")),
                        ),
                )
            })
            .map(|d| {
                #[cfg(target_os = "linux")]
                {
                    let presets = raesir_backend::overlay::linux_tools::FPS_LIMIT_PRESETS;
                    let limit = presets[self.deck.qam_fps_index];
                    let fps_label = if limit == 0 {
                        "Uncapped".to_owned()
                    } else {
                        format!("{limit} FPS")
                    };
                    let mh_on = !self.deck.qam_mangohud_hidden;
                    d.child(
                        row_box("deck-qam-fps", fps_focused)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("zap").size(rems(1.2)))
                                    .child("FPS Limit"),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if limit > 0 {
                                        rgb(theme::ACCENT_HI)
                                    } else {
                                        rgb(theme::TEXT_MID)
                                    })
                                    .child(fps_label),
                            ),
                    )
                    .child(
                        row_box("deck-qam-mangohud", mh_focused)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("gauge").size(rems(1.2)))
                                    .child("MangoHud"),
                            )
                            .child(theme::filament_switch(mh_on, true))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_mangohud_hidden = !this.deck.qam_mangohud_hidden;
                                cx.notify();
                            })),
                    )
                }
                #[cfg(not(target_os = "linux"))]
                {
                    d
                }
            })
            .when_some(audio_rows, |d, (vol, mic_muted, v_f, m_f)| {
                d.child(
                    row_box("deck-qam-vol", v_f)
                        .child("Volume")
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(format!("{vol}%")),
                        ),
                )
                .child(
                    row_box("deck-qam-mic", m_f)
                        .child("Microphone")
                        .child(theme::filament_switch(!mic_muted, true)),
                )
            })
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .flex_col()
                    .gap(rems(0.5))
                    .child(
                        row_box("deck-qam-replay", replay_focused)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("camera").size(rems(1.2)))
                                    .child("Save Replay"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_open = false;
                                this.trigger_save_replay(cx);
                            })),
                    )
                    .child(
                        row_box("deck-qam-shot", shot_focused)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("camera").size(rems(1.2)))
                                    .child("Screenshot"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_open = false;
                                this.trigger_screenshot(cx);
                            })),
                    ),
            );

        div()
            .id("deck-qam-scrim")
            .absolute()
            .inset_0()
            .bg(rgba(theme::SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.deck.qam_open = false;
                    cx.notify();
                }),
            )
            .child(panel)
    }

    pub(crate) fn render_deck_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let running = self.active_running_game();
        let has_running = running.is_some();
        let focus = self.deck.menu_focus;
        let power_confirm = self.deck.power_confirm;

        let panel = theme::ink_panel()
            .absolute()
            .top(rems(4.3))
            .bottom(rems(1.1))
            .left(rems(1.1))
            .w(rems(19.5))
            .rounded(rems(1.5))
            .p(rems(1.0))
            .flex()
            .flex_col()
            .gap(rems(0.85))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(running, |d, (game, _)| {
                let stop_key = game.key.clone();
                let active_focused = focus == 0;
                d.child(
                    div()
                        .id("deck-menu-running")
                        .rounded(rems(1.05))
                        .bg(if active_focused {
                            rgba(theme::FOCUSED)
                        } else {
                            rgba(theme::INK_ELEVATED)
                        })
                        .p(rems(0.7))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.6))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child(game.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .text_color(rgb(0x8be0b0))
                                        .child("Running"),
                                ),
                        )
                        .child(
                            div()
                                .id("deck-menu-quit-game")
                                .size(rems(2.5))
                                .rounded_full()
                                .bg(rgba(theme::DANGER_SOFT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon("close").size(rems(1.15)).text_color(rgb(theme::DANGER)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.quit_running_game(stop_key.clone(), cx);
                                    this.deck.menu_open = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .children(DECK_MENU_ITEMS.iter().enumerate().map(|(i, &(ic, label))| {
                        let item_idx = usize::from(has_running) + i;
                        let is_focused = focus == item_idx;
                        div()
                            .id(("deck-menu-nav", i))
                            .rounded(rems(0.95))
                            .px(rems(0.85))
                            .py(rems(0.65))
                            .flex()
                            .items_center()
                            .gap(rems(0.75))
                            .cursor_pointer()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(is_focused, |d| {
                                d.bg(rgba(theme::FOCUSED)).text_color(rgb(theme::TEXT_HI))
                            })
                            .when(!is_focused, |d| {
                                d.text_color(rgb(theme::TEXT_MID))
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                            })
                            .child(icon(ic).size(rems(1.3)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.deck.menu_open = false;
                                match i {
                                    0 => this.set_deck_shelf(DeckShelf::Home, cx),
                                    1 => this.set_deck_shelf(DeckShelf::Library, cx),
                                    2 => this.toggle_downloads(cx),
                                    3 => this.toggle_friends(cx),
                                    4 => this.open_statistics(cx),
                                    5 => this.open_lan_share_modal(cx),
                                    6 => {
                                        this.menu = true;
                                        cx.notify();
                                    }
                                    _ => {}
                                }
                            }))
                    })),
            )
            .when_some(power_confirm, |d, action| {
                d.child(
                    div()
                        .rounded(rems(0.95))
                        .bg(rgba(theme::DANGER_SOFT))
                        .p(rems(0.75))
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .child(
                            div()
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(format!("Confirm {}?", action.label())),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(rems(0.5))
                                .child(
                                    div()
                                        .id("deck-power-confirm-yes")
                                        .flex_1()
                                        .py(rems(0.45))
                                        .rounded_full()
                                        .bg(rgb(theme::DANGER))
                                        .text_color(rgb(0x141618))
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::BOLD)
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child("Yes")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.deck.power_confirm = None;
                                            this.trigger_power_action(action, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("deck-power-confirm-no")
                                        .flex_1()
                                        .py(rems(0.45))
                                        .rounded_full()
                                        .bg(rgba(0xffffff1a))
                                        .text_color(rgb(theme::TEXT_HI))
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child("No")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.deck.power_confirm = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .mt_auto()
                    .grid()
                    .grid_cols(4)
                    .gap(rems(0.45))
                    .children(POWER_ACTIONS.iter().enumerate().map(|(i, &(action, ic))| {
                        let item_idx = usize::from(has_running) + DECK_MENU_ITEMS.len() + i;
                        let is_focused = focus == item_idx;
                        let danger = action == PowerAction::Shutdown;
                        div()
                            .id(("deck-power", i))
                            .h(rems(3.2))
                            .rounded(rems(0.95))
                            .bg(if is_focused {
                                rgb(theme::TEXT_HI)
                            } else if danger {
                                rgba(theme::DANGER_SOFT)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon(ic).size(rems(1.3)).text_color(if is_focused {
                                rgb(0x141618)
                            } else if danger {
                                rgb(theme::DANGER)
                            } else {
                                rgb(theme::TEXT_HI)
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_power_action(action, cx);
                            }))
                    })),
            );

        div()
            .id("deck-menu-scrim")
            .absolute()
            .inset_0()
            .bg(rgba(theme::SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.deck.menu_open = false;
                    this.deck.power_confirm = None;
                    cx.notify();
                }),
            )
            .child(panel)
    }
}

pub(crate) fn logo_rems(logo: &RenderImage, max_w: f32, max_h: f32) -> (f32, f32) {
    let sz = logo.size(0);
    let ratio = (sz.width.0 as f32 / sz.height.0.max(1) as f32).clamp(0.4, 8.);
    let h = max_h.min(max_w / ratio);
    (h * ratio, h)
}

pub(crate) fn store_badge_icon(store: &str) -> &'static str {
    match store {
        "steam" => "steam",
        "epic" => "epic",
        "epic_v2" => "epic_v2",
        "gog" => "gog",
        "ea" => "ea",
        "ubisoft" => "ubisoft",
        "xbox" => "xbox",
        "wargaming" => "wargaming",
        "sideload" => "sideload",
        "emulated" => "emulated",
        _ => "gamepad",
    }
}

pub(crate) fn render_deck_topbar(
    shelf: DeckShelf,
    family: GlyphFamily,
    status: &SystemStatus,
    downloads: Option<String>,
    filters_open: bool,
    has_active_filters: bool,
    filters_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    owner: WeakEntity<Launcher>,
) -> Div {
    let nav_owner = owner.clone();
    let search_owner = owner.clone();
    let filter_owner = owner.clone();
    let qam_owner = owner.clone();
    let menu_owner = owner.clone();
    let dl_owner = owner;

    let left_nav = pill()
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.35))
        .child(glyph_badge(family, Pad::LB).mr(rems(0.15)))
        .children(DeckShelf::ALL.into_iter().map(|tab| {
            let active = tab == shelf;
            let o = nav_owner.clone();
            div()
                .id(("deck-tab", tab as usize))
                .size(rems(2.3))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(active, |d| d.bg(rgba(0xffffff28)))
                .when(!active, |d| d.hover(|s| s.bg(rgba(0xffffff18))))
                .child(icon(tab.icon_name()).size(rems(1.25)).text_color(if active {
                    rgb(theme::TEXT_HI)
                } else {
                    rgb(theme::TEXT_MID)
                }))
                .on_click(move |_, _, cx| {
                    o.update(cx, |this, cx| this.set_deck_shelf(tab, cx)).ok();
                })
        }))
        .child(glyph_badge(family, Pad::RB).ml(rems(0.15)));

    let search_pill = pill()
        .id("deck-search-pill")
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.45))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
        .child(icon("search").size(rems(1.2)))
        .child(glyph_badge(family, Pad::Y))
        .on_click(move |_, window, cx| {
            search_owner
                .update(cx, |this, cx| {
                    if this.deck.shelf == DeckShelf::Home {
                        this.set_deck_shelf(DeckShelf::Library, cx);
                    }
                    this.open_pad_search(window, cx);
                })
                .ok();
        });

    let filter_pill = (shelf != DeckShelf::Home).then(|| {
        pill()
            .id("deck-filter-pill")
            .h(rems(BAR_HEIGHT))
            .px(rems(0.65))
            .gap(rems(0.45))
            .cursor_pointer()
            .when(filters_open || has_active_filters, |d| {
                d.bg(rgba(theme::SELECTED))
            })
            .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
            .on_prepaint(move |paint, _, _| {
                filters_bounds.set(paint.bounds);
            })
            .child(icon("filters").size(rems(1.2)).when(has_active_filters, |i| {
                i.text_color(rgb(theme::ACCENT_HI))
            }))
            .child(glyph_badge(family, Pad::X))
            .on_click(move |_, _, cx| {
                filter_owner
                    .update(cx, |this, cx| {
                        this.toggle_filters(cx);
                    })
                    .ok();
            })
    });

    let sys_pill = pill()
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.65))
        .when_some(downloads, |d, label| {
            let o = dl_owner.clone();
            d.child(
                div()
                    .id("deck-dl-pill")
                    .flex()
                    .items_center()
                    .gap(rems(0.3))
                    .cursor_pointer()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .text_color(rgb(theme::ACCENT_HI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon("install").size(rems(1.15)).text_color(rgb(theme::ACCENT_HI)))
                    .when(!label.is_empty(), |d| d.child(label))
                    .on_click(move |_, _, cx| {
                        o.update(cx, |this, cx| this.toggle_downloads(cx)).ok();
                    }),
            )
        })
        .when(!status.airplane_mode && status.bluetooth_powered == Some(true), |d| {
            let o = qam_owner.clone();
            d.child(
                div()
                    .id("deck-bluetooth")
                    .cursor_pointer()
                    .child(icon("bluetooth").size(rems(1.15)).text_color(rgb(0x8ec5ff)))
                    .on_click(move |_, _, cx| {
                        o.update(cx, |this, cx| this.toggle_overlay_window(cx)).ok();
                    }),
            )
        })
        .child({
            let o = qam_owner.clone();
            let (net_icon, net_color) = if status.airplane_mode {
                ("plane", rgb(theme::ACCENT))
            } else {
                match status.network {
                    NetworkStatus::Wifi => ("wifi", rgb(theme::TEXT_HI)),
                    NetworkStatus::Ethernet => ("ethernet-port", rgb(theme::TEXT_HI)),
                    NetworkStatus::Offline => ("wifi-off", rgb(theme::ACCENT)),
                }
            };
            div()
                .id("deck-network")
                .cursor_pointer()
                .child(icon(net_icon).size(rems(1.2)).text_color(net_color))
                .on_click(move |_, _, cx| {
                    o.update(cx, |this, cx| this.toggle_overlay_window(cx)).ok();
                })
        })
        .when_some(status.battery_percent, |d, pct| {
            let o = qam_owner.clone();
            let bat_icon = if status.battery_charging {
                "battery-charging"
            } else if pct >= 65 {
                "battery-full"
            } else if pct >= 25 {
                "battery-medium"
            } else {
                "battery-low"
            };
            let bat_color = if status.battery_charging {
                rgb(0x8be0b0)
            } else if pct <= 20 {
                rgb(theme::DANGER)
            } else {
                rgb(theme::TEXT_HI)
            };
            d.child(
                div()
                    .id("deck-battery")
                    .flex()
                    .items_center()
                    .gap(rems(0.3))
                    .cursor_pointer()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(bat_color)
                    .child(icon(bat_icon).size(rems(1.25)).text_color(bat_color))
                    .child(format!("{pct}%"))
                    .on_click(move |_, _, cx| {
                        o.update(cx, |this, cx| this.toggle_overlay_window(cx)).ok();
                    }),
            )
        })
        .child(
            div()
                .id("deck-clock")
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(rems(0.45))
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(status.clock_hhmm.clone())
                .child(glyph_badge(family, Pad::Select))
                .on_click(move |_, _, cx| {
                    qam_owner
                        .update(cx, |this, cx| this.toggle_overlay_window(cx))
                        .ok();
                }),
        );

    let menu_pill = pill()
        .id("deck-menu-btn")
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.45))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
        .child(icon("menu").size(rems(1.2)))
        .child(glyph_badge(family, Pad::Start))
        .on_click(move |_, _, cx| {
            menu_owner
                .update(cx, |this, cx| {
                    this.deck.menu_open = !this.deck.menu_open;
                    this.deck.menu_focus = 0;
                    this.deck.power_confirm = None;
                    cx.notify();
                })
                .ok();
        });

    crate::header::bar()
        .h(rems(BAR_HEIGHT))
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.55))
                .child(left_nav)
                .child(search_pill)
                .children(filter_pill),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.55))
                .child(sys_pill)
                .child(menu_pill),
        )
}

#[cfg(test)]
mod tests {
    use super::DeckShelf;

    #[test]
    fn deck_shelf_steps_cyclically_in_both_directions() {
        assert_eq!(DeckShelf::Home.step(1), DeckShelf::Library);
        assert_eq!(DeckShelf::Home.step(-1), DeckShelf::Store);
        assert_eq!(DeckShelf::Store.step(1), DeckShelf::Home);
    }
}
