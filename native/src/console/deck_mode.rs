use crate::{
    Launcher,
    artwork::HeroImages,
    console::{feedback::UiSound, glyphs::glyph_badge, osk::OskTarget},
    gamepad::{GlyphFamily, HapticCue, Pad},
    header::{BAR_HEIGHT, pill},
    icons::icon,
    theme,
};
use gpui::{prelude::*, *};
use raesir_backend::overlay::system::{
    BluetoothDevice, NetworkStatus, PowerAction, SystemStatus, WifiNetwork, in_gamescope_session,
    run_power_action,
};
use std::collections::{HashMap, HashSet};

pub const CONSOLE_TABS: [(u8, &str, &str); 5] = [
    (0, "all", "All"),
    (1, "library-symbolic", "Owned"),
    (2, "play-symbolic", "Available"),
    (3, "shopping-cart-symbolic", "Store"),
    (4, "tag-add-symbolic", "Discounts"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QamPage {
    #[default]
    Main,
    Wifi,
    Bluetooth,
}

#[derive(Clone)]
pub(crate) enum ConsolePrimaryAction {
    Launch,
    Install,
    SteamFreeInstall {
        offer_key: String,
        appid: u32,
        title: String,
    },
    EpicV2Checkout {
        offer_key: String,
        namespace: String,
        offer_id: String,
        title: String,
        price: Option<String>,
    },
    OpenStore {
        url: String,
        price: Option<String>,
    },
}

impl ConsolePrimaryAction {
    fn icon(&self) -> &'static str {
        match self {
            Self::Launch => "play",
            Self::Install | Self::SteamFreeInstall { .. } => "install",
            Self::EpicV2Checkout { .. } | Self::OpenStore { .. } => "store",
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Launch => "Play".into(),
            Self::Install => "Install".into(),
            Self::SteamFreeInstall { .. } => "Install free".into(),
            Self::EpicV2Checkout { price, .. } => price.clone().unwrap_or_else(|| "Store".into()),
            Self::OpenStore { price, .. } => price.clone().unwrap_or_else(|| "Store".into()),
        }
    }
}

pub(crate) const PLAY_HOLD_DURATION: std::time::Duration = std::time::Duration::from_millis(380);

pub struct PlayHoldState {
    pub game_key: String,
    pub anim_seq: u64,
    _task: Task<()>,
    pub(crate) key_release_task: Option<Task<()>>,
}

#[derive(Default)]
pub struct DeckState {
    pub shelf_anim_seq: u64,
    pub shelf_slide_dir: f32,
    pub play_hold_seq: u64,
    pub play_hold: Option<PlayHoldState>,
    pub play_hold_cooldown: Option<std::time::Instant>,
    pub hero_cache: HashMap<String, HeroImages>,
    pub hero_pending: HashSet<String>,
    pub menu_anim_seq: u64,
    pub qam_anim_seq: u64,
    pub menu_open: bool,
    pub menu_focus: usize,
    pub menu_scroll: ScrollHandle,
    pub qam_open: bool,
    pub qam_page: QamPage,
    pub qam_focus: usize,
    pub qam_scroll: ScrollHandle,
    pub qam_fps_index: usize,
    pub qam_mangohud_hidden: bool,
    pub qam_audio: Option<raesir_backend::overlay::audio::AudioState>,
    pub qam_wifi_networks: Vec<WifiNetwork>,
    pub qam_wifi_busy: bool,
    pub qam_wifi_status: Option<String>,
    pub qam_bt_devices: Vec<BluetoothDevice>,
    pub qam_bt_busy: bool,
    pub qam_bt_status: Option<String>,
    pub steam_autostarted: bool,
    pub power_confirm: Option<PowerAction>,
    pub system_status: SystemStatus,
    pub status_task: Option<Task<()>>,
}

const DECK_MENU_ITEMS: [(&str, &str); 6] = [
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

pub fn step_access(current: u8, delta: isize) -> u8 {
    let len = CONSOLE_TABS.len() as isize;
    ((current as isize + delta).rem_euclid(len)) as u8
}

impl Launcher {
    pub(crate) fn start_deck_status_polling(&mut self, cx: &mut Context<Self>) {
        if !self.deck.steam_autostarted
            && self.console_mode
            && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none()
        {
            self.deck.steam_autostarted = true;
            let backend = self.backend.clone();
            cx.background_executor()
                .spawn(async move {
                    let _ = backend.social_start_steam();
                })
                .detach();
        }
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

    pub(crate) fn set_console_access(&mut self, access: u8, cx: &mut Context<Self>) {
        let target = access.min((CONSOLE_TABS.len() - 1) as u8);
        if self.access != target {
            let len = CONSOLE_TABS.len() as isize;
            let diff = (target as isize - self.access as isize).rem_euclid(len);
            let going_right = diff > 0 && diff <= len / 2;
            self.deck.shelf_slide_dir = if going_right { 1.0 } else { -1.0 };
            self.deck.shelf_anim_seq = self.deck.shelf_anim_seq.wrapping_add(1);
            self.feedback(
                if going_right {
                    UiSound::TabRight
                } else {
                    UiSound::TabLeft
                },
                HapticCue::Tab,
            );
        }
        self.deck.menu_open = false;
        self.deck.power_confirm = None;
        self.access = target;
        if matches!(target, 3 | 4) {
            self.status = 0;
            self.os = 0;
            self.previous_status = None;
        } else if target == 1
            && self.os == 0
            && self.store.is_some_and(|s| crate::STORES[s] == "xbox")
        {
            self.status = 0;
        }
        self.filter(cx);
        self.desktop_pad.focus = crate::desktop_pad::DesktopFocus::Grid(0);
        self.desktop_pad.last_grid = 0;
    }

    pub(crate) fn step_console_access(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = step_access(self.access, delta);
        self.set_console_access(next, cx);
    }

    pub(crate) fn console_focused_game(&self) -> Option<&crate::library::Game> {
        let games = self.active_games();
        let vis_pos = self
            .desktop_pad
            .focused_grid()
            .unwrap_or(self.desktop_pad.last_grid);
        let idx = self
            .visible
            .get(vis_pos)
            .or_else(|| self.visible.first())
            .copied()?;
        games.get(idx)
    }

    pub(crate) fn request_console_focused_hero(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.console_focused_game().map(|g| g.source.clone()) else {
            return;
        };
        let key = source.key.clone();
        if self.deck.hero_cache.contains_key(&key) || !self.deck.hero_pending.insert(key.clone()) {
            return;
        }
        let backend = self.backend.clone();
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

    pub(crate) fn render_deck_hero_backdrop(&self) -> AnyElement {
        let focused_key = self.console_focused_game().map(|g| g.source.key.as_str());
        let hero_img = focused_key
            .and_then(|key| self.deck.hero_cache.get(key))
            .and_then(|imgs| imgs.hero.clone());
        let fallback_bg = focused_key
            .and_then(|key| self.artwork_cache.peek(key))
            .map(|ready| ready.background);

        if let Some(hero) = hero_img {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(rems(32.))
                .overflow_hidden()
                .child(img(hero).size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    90.,
                    linear_color_stop(rgba(0x07080ad8), 0.),
                    linear_color_stop(rgba(0x07080a22), 1.),
                )))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0x07080a44), 0.),
                    linear_color_stop(rgba(0x07080aff), 1.),
                )))
                .into_any_element()
        } else if let Some(bg) = fallback_bg {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(rems(32.))
                .overflow_hidden()
                .child(img(bg).size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0x07080a88), 0.),
                    linear_color_stop(rgba(0x07080aff), 1.),
                )))
                .into_any_element()
        } else {
            div().into_any_element()
        }
    }

    pub(crate) fn console_primary_action(
        &self,
        game: &crate::library::Game,
    ) -> Option<ConsolePrimaryAction> {
        let scope = self.library_scope();
        let installed_here = game.installed(scope, self.host) == 1;
        if installed_here && game.source.launch.is_some() {
            return Some(ConsolePrimaryAction::Launch);
        }
        if scope != 2 && raesir_backend::actions::can_install(&game.source) {
            return Some(ConsolePrimaryAction::Install);
        }
        if let Some(listing) = self
            .in_store_mode()
            .then(|| self.store_listings.get(&game.source.key))
            .flatten()
        {
            if self.steam_claim_available
                && let Some(offer) = listing.offers.iter().find(|offer| {
                    offer.game.store == "steam"
                        && !offer.owned_on_store
                        && !matches!(
                            offer.eligibility.verdict,
                            raesir_backend::store_search::EligibilityVerdict::Incompatible
                                | raesir_backend::store_search::EligibilityVerdict::Unavailable
                        )
                        && offer.price.as_ref().is_some_and(|p| p.is_free)
                        && offer.game.id.parse::<u32>().is_ok()
                })
                && let Ok(appid) = offer.game.id.parse::<u32>()
            {
                return Some(ConsolePrimaryAction::SteamFreeInstall {
                    offer_key: offer.game.key.clone(),
                    appid,
                    title: offer.game.title.clone(),
                });
            }
            if self.epic_v2_checkout_available
                && let Some(offer) = listing.offers.iter().find(|offer| {
                    offer.game.store == "epic_v2"
                        && !offer.owned_on_store
                        && !matches!(
                            offer.eligibility.verdict,
                            raesir_backend::store_search::EligibilityVerdict::Incompatible
                                | raesir_backend::store_search::EligibilityVerdict::Unavailable
                        )
                        && offer.epic_namespace.is_some()
                })
                && let Some(namespace) = offer.epic_namespace.clone()
            {
                let price = offer.price.as_ref().map(|p| {
                    if p.is_free {
                        "Get free".into()
                    } else {
                        p.formatted.clone()
                    }
                });
                return Some(ConsolePrimaryAction::EpicV2Checkout {
                    offer_key: offer.game.key.clone(),
                    namespace,
                    offer_id: offer.game.id.clone(),
                    title: offer.game.title.clone(),
                    price,
                });
            }
            if let Some(offer) = listing.offers.iter().find(|offer| {
                matches!(
                    offer.game.store_page.as_ref().map(|a| &a.target),
                    Some(raesir_backend::model::ActionTarget::Url { .. })
                )
            }) && let Some(raesir_backend::model::ActionTarget::Url { url }) =
                offer.game.store_page.as_ref().map(|a| &a.target)
            {
                let price = if offer.owned_on_store {
                    Some("Store".into())
                } else {
                    offer.price.as_ref().map(|p| {
                        if p.is_free {
                            "Free".into()
                        } else {
                            p.formatted.clone()
                        }
                    })
                };
                return Some(ConsolePrimaryAction::OpenStore {
                    url: url.clone(),
                    price,
                });
            }
        }
        if let Some(raesir_backend::model::ActionTarget::Url { url }) =
            game.source.store_page.as_ref().map(|a| &a.target)
        {
            return Some(ConsolePrimaryAction::OpenStore {
                url: url.clone(),
                price: None,
            });
        }
        None
    }

    pub(crate) fn run_console_primary_action(
        &mut self,
        game_key: String,
        action: ConsolePrimaryAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            ConsolePrimaryAction::Launch => self.action(game_key, "launch", cx),
            ConsolePrimaryAction::Install => self.action(game_key, "install", cx),
            ConsolePrimaryAction::SteamFreeInstall {
                offer_key,
                appid,
                title,
            } => self.claim_steam_free(offer_key, appid, true, title, cx),
            ConsolePrimaryAction::EpicV2Checkout {
                offer_key,
                namespace,
                offer_id,
                title,
                ..
            } => self.checkout_epic_v2(offer_key, namespace, offer_id, title, cx),
            ConsolePrimaryAction::OpenStore { url, .. } => {
                if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                    cx.open_url(&url);
                } else {
                    self.notice(
                        "Client actions are disabled in this diagnostic profile".into(),
                        cx,
                    );
                }
            }
        }
    }

    pub(crate) fn start_play_hold(
        &mut self,
        game_key: String,
        action: ConsolePrimaryAction,
        cx: &mut Context<Self>,
    ) {
        if let Some(hold) = self.deck.play_hold.as_mut()
            && hold.game_key == game_key
        {
            hold.key_release_task = None;
            return;
        }
        if self
            .deck
            .play_hold_cooldown
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(600))
        {
            return;
        }
        self.deck.play_hold_cooldown = None;
        self.deck.play_hold_seq = self.deck.play_hold_seq.wrapping_add(1);
        let anim_seq = self.deck.play_hold_seq;
        let launch_key = game_key.clone();
        self.feedback(UiSound::Move, HapticCue::Tick);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PLAY_HOLD_DURATION).await;
            this.update(cx, |this, cx| {
                if !this
                    .deck
                    .play_hold
                    .as_ref()
                    .is_some_and(|h| h.anim_seq == anim_seq)
                {
                    return;
                }
                this.deck.play_hold = None;
                this.deck.play_hold_cooldown = Some(std::time::Instant::now());
                this.feedback(UiSound::Confirm, HapticCue::Confirm);
                this.run_console_primary_action(launch_key, action, cx);
                cx.notify();
            })
            .ok();
        });
        self.deck.play_hold = Some(PlayHoldState {
            game_key,
            anim_seq,
            _task: task,
            key_release_task: None,
        });
        cx.notify();
    }

    pub(crate) fn defer_keyboard_play_hold_release(&mut self, cx: &mut Context<Self>) {
        let Some(anim_seq) = self.deck.play_hold.as_ref().map(|h| h.anim_seq) else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(25))
                .await;
            this.update(cx, |this, cx| {
                if this
                    .deck
                    .play_hold
                    .as_ref()
                    .is_some_and(|h| h.anim_seq == anim_seq)
                {
                    this.finish_play_hold_as_tap(cx);
                }
            })
            .ok();
        });
        if let Some(hold) = self.deck.play_hold.as_mut() {
            hold.key_release_task = Some(task);
        }
    }

    pub(crate) fn finish_play_hold_as_tap(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(hold) = self.deck.play_hold.take() else {
            return false;
        };
        self.feedback(UiSound::Confirm, HapticCue::Confirm);
        self.open_details(&hold.game_key, cx);
        true
    }

    pub(crate) fn cancel_play_hold(&mut self, cx: &mut Context<Self>) {
        self.deck.play_hold_cooldown = None;
        if self.deck.play_hold.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn render_deck_hero_header(&self, cx: &mut Context<Self>) -> Option<Div> {
        let game = self.console_focused_game()?;
        let key = game.source.key.clone();
        let title = game.title.clone();
        let primary_action = self.console_primary_action(game);
        let can_mods = raesir_backend::mods::can_browse_mods(&game.source);
        let hours = {
            let steam_secs = u64::from(
                game.source
                    .steam_play_history
                    .and_then(|h| h.minutes_played)
                    .unwrap_or_default(),
            ) * 60;
            let secs = self
                .backend
                .local_playtime_seconds(&key)
                .max(steam_secs);
            (secs >= 60).then(|| {
                let h = secs as f64 / 3600.0;
                if h >= 10.0 {
                    format!("{h:.0}h")
                } else {
                    format!("{h:.1}h")
                }
            })
        };
        let logo = self
            .deck
            .hero_cache
            .get(&key)
            .and_then(|imgs| imgs.logo.clone());

        let launch_key = key.clone();
        let mods_key = key.clone();
        let hold_anim_seq = self
            .deck
            .play_hold
            .as_ref()
            .filter(|h| h.game_key == key)
            .map(|h| h.anim_seq);
        let a_label = self.gamepad_family.button_label(Pad::A);

        Some(
            div()
                .w_full()
                .h(rems(12.0))
                .pb(rems(0.9))
                .flex()
                .flex_col()
                .justify_end()
                .gap(rems(0.75))
                .child(if let Some(logo) = logo {
                    let (w, h) = logo_rems(&logo, 26., 5.2);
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
                        .max_w(rems(38.))
                        .truncate()
                        .text_size(rems(2.25))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_HI))
                        .child(title)
                        .into_any_element()
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.6))
                        .when_some(primary_action, |d, primary| {
                            let play_icon = primary.icon();
                            let play_label = primary.label();
                            d.child(
                                div()
                                    .id("deck-hero-play")
                                    .relative()
                                    .overflow_hidden()
                                    .h(rems(2.9))
                                    .px(rems(1.25))
                                    .rounded_full()
                                    .bg(rgb(theme::TEXT_HI))
                                    .text_color(rgb(0x141618))
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .font_weight(FontWeight::BOLD)
                                    .shadow(theme::floating_shadow())
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .when_some(hold_anim_seq, |d, seq| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .rounded_full()
                                                .bg(rgb(theme::ACCENT))
                                                .with_animation(
                                                    ("deck-play-hold", seq),
                                                    Animation::new(PLAY_HOLD_DURATION)
                                                        .with_easing(linear),
                                                    |bar, p| bar.w(relative(p)),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .relative()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.5))
                                            .child(
                                                icon(play_icon)
                                                    .size(rems(1.15))
                                                    .text_color(rgb(0x141618)),
                                            )
                                            .child(play_label)
                                            .child(
                                                div()
                                                    .ml(rems(0.15))
                                                    .pl(rems(0.45))
                                                    .pr(rems(0.25))
                                                    .h(rems(1.85))
                                                    .rounded_full()
                                                    .bg(rgba(0x1416181a))
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(0.3))
                                                    .child(
                                                        div()
                                                            .text_size(rems(
                                                                crate::CARD_TITLE_FONT_SIZE,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgba(0x141618b8))
                                                            .child("Hold"),
                                                    )
                                                    .child(
                                                        div()
                                                            .size(rems(1.45))
                                                            .rounded_full()
                                                            .bg(rgba(0x141618cc))
                                                            .text_color(rgb(theme::TEXT_HI))
                                                            .text_size(rems(
                                                                crate::CARD_TITLE_FONT_SIZE,
                                                            ))
                                                            .font_weight(FontWeight::BOLD)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(a_label),
                                                    ),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_console_primary_action(
                                            launch_key.clone(),
                                            primary.clone(),
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .when(can_mods, |d| {
                            d.child(
                                pill()
                                    .id("deck-hero-mods")
                                    .h(rems(2.9))
                                    .px(rems(0.95))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
                                    .gap(rems(0.45))
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child(icon("mods").size(rems(1.1)))
                                    .child("Mods")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_mods(&mods_key, window, cx);
                                    })),
                            )
                        })
                        .when_some(hours, |d, hrs| {
                            d.child(
                                pill()
                                    .h(rems(2.9))
                                    .px(rems(0.85))
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .text_color(rgb(theme::TEXT_MID))
                                    .child(hrs),
                            )
                        }),
                ),
        )
    }

    pub(crate) fn on_deck_menu_pad(
        &mut self,
        pad: Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_running = self.active_running_game().is_some();
        let total = usize::from(has_running) + DECK_MENU_ITEMS.len() + POWER_ACTIONS.len();
        if let Some(action) = self.deck.power_confirm {
            match pad {
                Pad::A => {
                    self.deck.power_confirm = None;
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.trigger_power_action(action, cx);
                }
                Pad::B | Pad::Start => {
                    self.deck.power_confirm = None;
                    self.feedback(UiSound::Back, HapticCue::Back);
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
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::Down | Pad::Right => {
                self.deck.menu_focus = (self.deck.menu_focus + 1) % total;
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::ScrollUp => {
                let offset = self.deck.menu_scroll.offset();
                self.deck
                    .menu_scroll
                    .set_offset(point(offset.x, (offset.y + px(72.)).min(px(0.))));
                cx.notify();
            }
            Pad::ScrollDown => {
                let offset = self.deck.menu_scroll.offset();
                self.deck
                    .menu_scroll
                    .set_offset(point(offset.x, offset.y - px(72.)));
                cx.notify();
            }
            Pad::B | Pad::Start => {
                self.deck.menu_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            Pad::A => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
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
                        0 => {
                            self.details = None;
                            self.mods = None;
                            cx.notify();
                        }
                        1 => {
                            self.toggle_downloads(cx);
                            if self.downloads_open {
                                self.desktop_pad.enter_downloads();
                            }
                        }
                        2 => self.toggle_friends(cx),
                        3 => self.open_statistics(cx),
                        4 => self.open_lan_share_modal(cx),
                        5 => {
                            self.menu = true;
                            self.refresh_steam_shader_settings(cx);
                            self.desktop_pad.enter_settings();
                            cx.notify();
                        }
                        _ => {}
                    }
                } else {
                    let p_idx = idx - DECK_MENU_ITEMS.len();
                    if let Some(&(action, _)) = POWER_ACTIONS.get(p_idx) {
                        self.request_power_action(action, window, cx);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn request_power_action(
        &mut self,
        action: PowerAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == PowerAction::DesktopMode && !in_gamescope_session() {
            self.deck.power_confirm = None;
            self.deck.menu_open = false;
            self.toggle_console_mode(window, cx);
            return;
        }
        if matches!(
            action,
            PowerAction::DesktopMode | PowerAction::Reboot | PowerAction::Shutdown
        ) && self.deck.power_confirm != Some(action)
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

    pub(crate) fn toggle_deck_qam(&mut self, cx: &mut Context<Self>) {
        self.deck.qam_open = !self.deck.qam_open;
        if self.deck.qam_open {
            self.deck.menu_open = false;
            self.deck.qam_page = QamPage::Main;
            self.deck.qam_focus = 0;
            self.deck.qam_anim_seq = self.deck.qam_anim_seq.wrapping_add(1);
            self.feedback(UiSound::Open, HapticCue::Open);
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
        } else {
            self.feedback(UiSound::Close, HapticCue::Back);
        }
        cx.notify();
    }

    fn open_qam_wifi(&mut self, cx: &mut Context<Self>) {
        self.deck.qam_page = QamPage::Wifi;
        self.deck.qam_focus = 0;
        self.deck.qam_wifi_status = None;
        self.refresh_wifi_networks(true, cx);
        cx.notify();
    }

    fn refresh_wifi_networks(&mut self, rescan: bool, cx: &mut Context<Self>) {
        self.deck.qam_wifi_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (res, sys) = cx
                .background_executor()
                .spawn(async move {
                    let list = raesir_backend::overlay::system::list_wifi_networks(rescan);
                    let sys = raesir_backend::overlay::system::read_system_status();
                    (list, sys)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_wifi_busy = false;
                this.deck.system_status = sys;
                match res {
                    Ok(list) => {
                        this.deck.qam_wifi_networks = list;
                        this.deck.qam_wifi_status = None;
                    }
                    Err(err) => {
                        this.deck.qam_wifi_status = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn connect_wifi_network(
        &mut self,
        ssid: String,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.deck.qam_wifi_busy = true;
        self.deck.qam_wifi_status = Some(format!("Connecting to {ssid}…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ssid_bg = ssid.clone();
            let (res, list, sys) = cx
                .background_executor()
                .spawn(async move {
                    let res = raesir_backend::overlay::system::connect_wifi(
                        &ssid_bg,
                        password.as_deref(),
                    );
                    let list = raesir_backend::overlay::system::list_wifi_networks(false).ok();
                    let sys = raesir_backend::overlay::system::read_system_status();
                    (res, list, sys)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_wifi_busy = false;
                this.deck.system_status = sys;
                if let Some(list) = list {
                    this.deck.qam_wifi_networks = list;
                }
                match res {
                    Ok(()) => {
                        this.deck.qam_wifi_status = Some(format!("Connected to {ssid}"));
                    }
                    Err(err) => {
                        this.deck.qam_wifi_status = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn disconnect_wifi_network(&mut self, ssid: String, cx: &mut Context<Self>) {
        self.deck.qam_wifi_busy = true;
        self.deck.qam_wifi_status = Some(format!("Disconnecting {ssid}…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ssid_bg = ssid.clone();
            let (res, list, sys) = cx
                .background_executor()
                .spawn(async move {
                    let res = raesir_backend::overlay::system::disconnect_wifi(&ssid_bg);
                    let list = raesir_backend::overlay::system::list_wifi_networks(false).ok();
                    let sys = raesir_backend::overlay::system::read_system_status();
                    (res, list, sys)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_wifi_busy = false;
                this.deck.system_status = sys;
                if let Some(list) = list {
                    this.deck.qam_wifi_networks = list;
                }
                this.deck.qam_wifi_status = res.err();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn forget_wifi_network(&mut self, ssid: String, cx: &mut Context<Self>) {
        self.deck.qam_wifi_busy = true;
        self.deck.qam_wifi_status = Some(format!("Forgetting {ssid}…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ssid_bg = ssid.clone();
            let (res, list, sys) = cx
                .background_executor()
                .spawn(async move {
                    let res = raesir_backend::overlay::system::forget_wifi(&ssid_bg);
                    let list = raesir_backend::overlay::system::list_wifi_networks(false).ok();
                    let sys = raesir_backend::overlay::system::read_system_status();
                    (res, list, sys)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_wifi_busy = false;
                this.deck.system_status = sys;
                if let Some(list) = list {
                    this.deck.qam_wifi_networks = list;
                }
                this.deck.qam_wifi_status = match res {
                    Ok(()) => Some(format!("Forgot {ssid}")),
                    Err(err) => Some(err),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_qam_bluetooth(&mut self, cx: &mut Context<Self>) {
        self.deck.qam_page = QamPage::Bluetooth;
        self.deck.qam_focus = 0;
        self.deck.qam_bt_status = None;
        self.refresh_bluetooth_devices(0, cx);
        cx.notify();
    }

    fn refresh_bluetooth_devices(&mut self, scan_secs: u64, cx: &mut Context<Self>) {
        self.deck.qam_bt_busy = true;
        if scan_secs > 0 {
            self.deck.qam_bt_status = Some("Scanning for devices…".into());
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (res, sys) = cx
                .background_executor()
                .spawn(async move {
                    let list = raesir_backend::overlay::system::list_bluetooth_devices(scan_secs);
                    let sys = raesir_backend::overlay::system::read_system_status();
                    (list, sys)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_bt_busy = false;
                this.deck.system_status = sys;
                match res {
                    Ok(list) => {
                        this.deck.qam_bt_devices = list;
                        this.deck.qam_bt_status = None;
                    }
                    Err(err) => {
                        this.deck.qam_bt_status = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn activate_bluetooth_device(&mut self, dev: BluetoothDevice, cx: &mut Context<Self>) {
        self.deck.qam_bt_busy = true;
        let label = dev.name.clone();
        self.deck.qam_bt_status = Some(if dev.connected {
            format!("Disconnecting {label}…")
        } else if dev.paired {
            format!("Connecting {label}…")
        } else {
            format!("Pairing {label}…")
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (res, list) = cx
                .background_executor()
                .spawn(async move {
                    let res = if dev.connected {
                        raesir_backend::overlay::system::disconnect_bluetooth(&dev.mac)
                    } else {
                        raesir_backend::overlay::system::connect_bluetooth(&dev.mac, dev.paired)
                    };
                    let list = raesir_backend::overlay::system::list_bluetooth_devices(0).ok();
                    (res, list)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_bt_busy = false;
                if let Some(list) = list {
                    this.deck.qam_bt_devices = list;
                }
                this.deck.qam_bt_status = res.err();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_bluetooth_device(&mut self, dev: BluetoothDevice, cx: &mut Context<Self>) {
        self.deck.qam_bt_busy = true;
        self.deck.qam_bt_status = Some(format!("Removing {}…", dev.name));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = dev.name.clone();
            let (res, list) = cx
                .background_executor()
                .spawn(async move {
                    let res = raesir_backend::overlay::system::remove_bluetooth(&dev.mac);
                    let list = raesir_backend::overlay::system::list_bluetooth_devices(0).ok();
                    (res, list)
                })
                .await;
            this.update(cx, |this, cx| {
                this.deck.qam_bt_busy = false;
                if let Some(list) = list {
                    this.deck.qam_bt_devices = list;
                }
                this.deck.qam_bt_status = match res {
                    Ok(()) => Some(format!("Removed {name}")),
                    Err(err) => Some(err),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn on_deck_qam_wifi_pad(&mut self, pad: Pad, cx: &mut Context<Self>) {
        let count = 2 + self.deck.qam_wifi_networks.len();
        let cur = self.deck.qam_focus.min(count.saturating_sub(1));
        match pad {
            Pad::Up => {
                self.deck.qam_focus = if cur == 0 { count - 1 } else { cur - 1 };
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::Down => {
                self.deck.qam_focus = (cur + 1) % count;
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::ScrollUp => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, (offset.y + px(72.)).min(px(0.))));
                cx.notify();
            }
            Pad::ScrollDown => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, offset.y - px(72.)));
                cx.notify();
            }
            Pad::B => {
                self.deck.qam_page = QamPage::Main;
                self.deck.qam_focus = 2;
                self.feedback(UiSound::Back, HapticCue::Back);
                cx.notify();
            }
            Pad::Select => {
                self.deck.qam_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            Pad::X if cur >= 2 => {
                if let Some(net) = self.deck.qam_wifi_networks.get(cur - 2).cloned()
                    && (net.known || net.active)
                {
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.forget_wifi_network(net.ssid, cx);
                }
            }
            Pad::A => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                match cur {
                    0 => {
                        let target = !self.deck.system_status.wifi_connected;
                        self.deck.system_status.wifi_connected = target;
                        cx.spawn(async move |this, cx| {
                            let _ = cx
                                .background_executor()
                                .spawn(async move {
                                    raesir_backend::overlay::system::toggle_wifi(target)
                                })
                                .await;
                            this.update(cx, |this, cx| {
                                if target {
                                    this.refresh_wifi_networks(true, cx);
                                } else {
                                    this.deck.qam_wifi_networks.clear();
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                        cx.notify();
                    }
                    1 => {
                        self.refresh_wifi_networks(true, cx);
                    }
                    idx => {
                        if let Some(net) = self.deck.qam_wifi_networks.get(idx - 2).cloned() {
                            if net.active {
                                self.disconnect_wifi_network(net.ssid, cx);
                            } else if net.known || !net.secured {
                                self.connect_wifi_network(net.ssid, None, cx);
                            } else {
                                let title = format!("Wi-Fi password · {}", net.ssid);
                                self.open_osk(&title, OskTarget::WifiPassword { ssid: net.ssid }, "", cx);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn on_deck_qam_bt_pad(&mut self, pad: Pad, cx: &mut Context<Self>) {
        let count = 2 + self.deck.qam_bt_devices.len();
        let cur = self.deck.qam_focus.min(count.saturating_sub(1));
        match pad {
            Pad::Up => {
                self.deck.qam_focus = if cur == 0 { count - 1 } else { cur - 1 };
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::Down => {
                self.deck.qam_focus = (cur + 1) % count;
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::ScrollUp => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, (offset.y + px(72.)).min(px(0.))));
                cx.notify();
            }
            Pad::ScrollDown => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, offset.y - px(72.)));
                cx.notify();
            }
            Pad::B => {
                self.deck.qam_page = QamPage::Main;
                self.deck.qam_focus = 3;
                self.feedback(UiSound::Back, HapticCue::Back);
                cx.notify();
            }
            Pad::Select => {
                self.deck.qam_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            Pad::X if cur >= 2 => {
                if let Some(dev) = self.deck.qam_bt_devices.get(cur - 2).cloned()
                    && (dev.paired || dev.connected)
                {
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.remove_bluetooth_device(dev, cx);
                }
            }
            Pad::A => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                match cur {
                    0 => {
                        let target = !self.deck.system_status.bluetooth_powered.unwrap_or(false);
                        self.deck.system_status.bluetooth_powered = Some(target);
                        cx.spawn(async move |this, cx| {
                            let _ = cx
                                .background_executor()
                                .spawn(async move {
                                    raesir_backend::overlay::system::toggle_bluetooth(target)
                                })
                                .await;
                            this.update(cx, |this, cx| {
                                if target {
                                    this.refresh_bluetooth_devices(0, cx);
                                } else {
                                    this.deck.qam_bt_devices.clear();
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                        cx.notify();
                    }
                    1 => {
                        self.refresh_bluetooth_devices(5, cx);
                    }
                    idx => {
                        if let Some(dev) = self.deck.qam_bt_devices.get(idx - 2).cloned() {
                            self.activate_bluetooth_device(dev, cx);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_deck_qam_pad(
        &mut self,
        pad: Pad,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.deck.qam_page {
            QamPage::Wifi => {
                self.on_deck_qam_wifi_pad(pad, cx);
                return;
            }
            QamPage::Bluetooth => {
                self.on_deck_qam_bt_pad(pad, cx);
                return;
            }
            QamPage::Main => {}
        }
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
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::Down => {
                self.deck.qam_focus = (cur + 1) % count;
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::ScrollUp => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, (offset.y + px(72.)).min(px(0.))));
                cx.notify();
            }
            Pad::ScrollDown => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, offset.y - px(72.)));
                cx.notify();
            }
            Pad::B | Pad::Select => {
                self.deck.qam_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            Pad::Left | Pad::Right => {
                self.feedback(UiSound::Move, HapticCue::Tick);
                let delta: i32 = if pad == Pad::Left { -1 } else { 1 };
                match rows[cur] {
                    "brightness" => {
                        if let Some(pct) = self.deck.system_status.brightness_percent {
                            let next = (pct as i32 + delta * 10).clamp(5, 100) as u8;
                            self.deck.system_status.brightness_percent = Some(next);
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = raesir_backend::overlay::system::set_brightness_percent(
                                        next,
                                    );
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
            Pad::A => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                match rows[cur] {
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
                                let _ =
                                    raesir_backend::overlay::system::toggle_airplane_mode(enabling);
                            })
                            .detach();
                        cx.notify();
                    }
                    "offline" => {
                        let going_offline =
                            self.deck.system_status.network != NetworkStatus::Offline;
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
                        self.open_qam_wifi(cx);
                    }
                    "bluetooth" => {
                        self.open_qam_bluetooth(cx);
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
                }
            }
            Pad::X => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                match rows[cur] {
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
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub(crate) fn render_deck_qam(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sys = &self.deck.system_status;
        let focus = self.deck.qam_focus;
        let page = self.deck.qam_page;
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
                .flex_none()
                .rounded(rems(0.85))
                .border_2()
                .border_color(if focused {
                    rgba(theme::FOCUS_RING)
                } else {
                    rgba(0x00000000)
                })
                .px(rems(0.8))
                .py(rems(0.42))
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.55))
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

        let qam_anim_seq = self.deck.qam_anim_seq;
        let rows_list = div()
            .id("deck-qam-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.deck.qam_scroll)
            .flex()
            .flex_col()
            .gap(rems(0.4))
            .child(
                row_box("deck-qam-airplane", airplane_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("plane").size(rems(1.15)))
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
                                let _ =
                                    raesir_backend::overlay::system::toggle_airplane_mode(enabling);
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
                            .child(icon("wifi-off").size(rems(1.15)))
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
                            .child(icon("wifi").size(rems(1.15)))
                            .child("Wi-Fi"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4))
                            .child(
                                div()
                                    .text_color(if wifi_on {
                                        rgb(0x8be0b0)
                                    } else {
                                        rgb(theme::TEXT_MID)
                                    })
                                    .child(if wifi_on { "On" } else { "Off" }),
                            )
                            .child(icon("next").size(rems(1.0)).text_color(rgb(theme::TEXT_MID))),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_qam_wifi(cx);
                    })),
            )
            .child(
                row_box("deck-qam-bt", bt_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("bluetooth").size(rems(1.15)))
                            .child("Bluetooth"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4))
                            .child(
                                div()
                                    .text_color(if bt_on {
                                        rgb(0x8be0b0)
                                    } else {
                                        rgb(theme::TEXT_MID)
                                    })
                                    .child(if bt_on { "On" } else { "Off" }),
                            )
                            .child(icon("next").size(rems(1.0)).text_color(rgb(theme::TEXT_MID))),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_qam_bluetooth(cx);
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
                                    .child(icon("cloud").size(rems(1.15)).when(lan_on, |i| {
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
                                .child(icon("sun").size(rems(1.15)))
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
                                    .child(icon("zap").size(rems(1.15)))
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
                                    .child(icon("gauge").size(rems(1.15)))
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
                row_box("deck-qam-replay", replay_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("camera").size(rems(1.15)))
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
                            .child(icon("camera").size(rems(1.15)))
                            .child("Screenshot"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.deck.qam_open = false;
                        this.trigger_screenshot(cx);
                    })),
            );

        let (header_icon, header_title, body_list) = match page {
            QamPage::Main => ("gauge", "Quick Access", rows_list),
            QamPage::Wifi => {
                let mut list = div()
                    .id("deck-qam-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.deck.qam_scroll)
                    .flex()
                    .flex_col()
                    .gap(rems(0.4))
                    .child(
                        row_box("deck-qam-wifi-toggle", focus == 0)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("wifi").size(rems(1.15)))
                                    .child("Wi-Fi"),
                            )
                            .child(theme::filament_switch(wifi_on, true))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_focus = 0;
                                this.on_deck_qam_wifi_pad(Pad::A, cx);
                            })),
                    )
                    .child(
                        row_box("deck-qam-wifi-scan", focus == 1)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("sync").size(rems(1.15)))
                                    .child(if self.deck.qam_wifi_busy {
                                        "Scanning…"
                                    } else {
                                        "Scan networks"
                                    }),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_wifi_networks(true, cx);
                            })),
                    );
                if let Some(status) = self.deck.qam_wifi_status.as_ref() {
                    list = list.child(
                        div()
                            .px(rems(0.4))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_MID))
                            .child(status.clone()),
                    );
                }
                for (i, net) in self.deck.qam_wifi_networks.iter().enumerate() {
                    let row_focused = focus == i + 2;
                    let net_click = net.clone();
                    let status_text = if net.active {
                        "Connected"
                    } else if net.known {
                        "Saved"
                    } else {
                        ""
                    };
                    list = list.child(
                        div()
                            .id(("deck-qam-wifi-net", i))
                            .w_full()
                            .flex_none()
                            .rounded(rems(0.85))
                            .border_2()
                            .border_color(if row_focused {
                                rgba(theme::FOCUS_RING)
                            } else {
                                rgba(0x00000000)
                            })
                            .px(rems(0.8))
                            .py(rems(0.42))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.45))
                            .cursor_pointer()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .bg(if row_focused {
                                rgba(theme::FOCUSED)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.45))
                                    .child(
                                        icon(if net.active { "check" } else { "wifi" })
                                            .size(rems(1.1))
                                            .when(net.active, |ic| ic.text_color(rgb(0x8be0b0))),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(if net.active {
                                                rgb(0x8be0b0)
                                            } else {
                                                rgb(theme::TEXT_HI)
                                            })
                                            .child(net.ssid.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.35))
                                    .when(!status_text.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_color(if net.active {
                                                    rgb(0x8be0b0)
                                                } else {
                                                    rgb(theme::TEXT_MID)
                                                })
                                                .child(status_text),
                                        )
                                    })
                                    .when(net.secured && !net.active, |d| {
                                        d.child(
                                            icon("age")
                                                .size(rems(0.95))
                                                .text_color(rgb(theme::TEXT_MID)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_color(rgb(theme::TEXT_MID))
                                            .child(format!("{}%", net.signal)),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if net_click.active {
                                    this.disconnect_wifi_network(net_click.ssid.clone(), cx);
                                } else if net_click.known || !net_click.secured {
                                    this.connect_wifi_network(net_click.ssid.clone(), None, cx);
                                } else {
                                    let title = format!("Wi-Fi password · {}", net_click.ssid);
                                    this.open_osk(
                                        &title,
                                        OskTarget::WifiPassword {
                                            ssid: net_click.ssid.clone(),
                                        },
                                        "",
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                ("wifi", "Wi-Fi", list)
            }
            QamPage::Bluetooth => {
                let mut list = div()
                    .id("deck-qam-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.deck.qam_scroll)
                    .flex()
                    .flex_col()
                    .gap(rems(0.4))
                    .child(
                        row_box("deck-qam-bt-toggle", focus == 0)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("bluetooth").size(rems(1.15)))
                                    .child("Bluetooth"),
                            )
                            .child(theme::filament_switch(bt_on, true))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_focus = 0;
                                this.on_deck_qam_bt_pad(Pad::A, cx);
                            })),
                    )
                    .child(
                        row_box("deck-qam-bt-scan", focus == 1)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("sync").size(rems(1.15)))
                                    .child(if self.deck.qam_bt_busy {
                                        "Scanning…"
                                    } else {
                                        "Scan for devices"
                                    }),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_bluetooth_devices(5, cx);
                            })),
                    );
                if let Some(status) = self.deck.qam_bt_status.as_ref() {
                    list = list.child(
                        div()
                            .px(rems(0.4))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_MID))
                            .child(status.clone()),
                    );
                }
                for (i, dev) in self.deck.qam_bt_devices.iter().enumerate() {
                    let row_focused = focus == i + 2;
                    let dev_click = dev.clone();
                    let state_label = if dev.connected {
                        "Connected"
                    } else if dev.paired {
                        "Paired"
                    } else {
                        "Pair"
                    };
                    list = list.child(
                        div()
                            .id(("deck-qam-bt-dev", i))
                            .w_full()
                            .flex_none()
                            .rounded(rems(0.85))
                            .border_2()
                            .border_color(if row_focused {
                                rgba(theme::FOCUS_RING)
                            } else {
                                rgba(0x00000000)
                            })
                            .px(rems(0.8))
                            .py(rems(0.42))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.45))
                            .cursor_pointer()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .bg(if row_focused {
                                rgba(theme::FOCUSED)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.45))
                                    .child(
                                        icon(if dev.connected { "check" } else { "bluetooth" })
                                            .size(rems(1.1))
                                            .when(dev.connected, |ic| ic.text_color(rgb(0x8be0b0))),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(if dev.connected {
                                                rgb(0x8be0b0)
                                            } else {
                                                rgb(theme::TEXT_HI)
                                            })
                                            .child(dev.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(if dev.connected {
                                        rgb(0x8be0b0)
                                    } else {
                                        rgb(theme::TEXT_MID)
                                    })
                                    .child(state_label),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.activate_bluetooth_device(dev_click.clone(), cx);
                            })),
                    );
                }
                ("bluetooth", "Bluetooth", list)
            }
        };

        let panel = theme::ink_panel()
            .absolute()
            .top(rems(4.1))
            .bottom(rems(0.9))
            .right(rems(1.0))
            .w(rems(22.5))
            .rounded(rems(1.35))
            .p(rems(0.85))
            .flex()
            .flex_col()
            .gap(rems(0.55))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(rems(0.2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(
                                icon(header_icon)
                                    .size(rems(1.2))
                                    .text_color(rgb(theme::ACCENT)),
                            )
                            .child(
                                div()
                                    .text_size(rems(1.25))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child(header_title),
                            ),
                    )
                    .child(
                        div()
                            .id("deck-qam-close")
                            .cursor_pointer()
                            .child(glyph_badge(self.gamepad_family, Pad::B))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match page {
                                    QamPage::Main => this.deck.qam_open = false,
                                    QamPage::Wifi => {
                                        this.deck.qam_page = QamPage::Main;
                                        this.deck.qam_focus = 2;
                                    }
                                    QamPage::Bluetooth => {
                                        this.deck.qam_page = QamPage::Main;
                                        this.deck.qam_focus = 3;
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(body_list)
            .with_animation(
                ("deck-qam-in", qam_anim_seq),
                Animation::new(millis(200)).with_easing(ease_out_quint()),
                |panel, p| {
                    panel
                        .opacity(0.35 + 0.65 * p)
                        .mr(rems(-(1.0 - p) * 14.0))
                },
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
        let menu_anim_seq = self.deck.menu_anim_seq;

        let panel = theme::ink_panel()
            .absolute()
            .top(rems(4.1))
            .bottom(rems(0.9))
            .left(rems(1.0))
            .w(rems(19.5))
            .rounded(rems(1.35))
            .p(rems(0.85))
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(running, |d, (game, _)| {
                let stop_key = game.key.clone();
                let active_focused = focus == 0;
                d.child(
                    div()
                        .id("deck-menu-running")
                        .rounded(rems(1.05))
                        .border_2()
                        .border_color(if active_focused {
                            rgba(theme::FOCUS_RING)
                        } else {
                            rgba(0x00000000)
                        })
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
                            .rounded(rems(0.85))
                            .border_2()
                            .border_color(if is_focused {
                                rgba(theme::FOCUS_RING)
                            } else {
                                rgba(0x00000000)
                            })
                            .px(rems(0.8))
                            .py(rems(0.5))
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
                            .child(icon(ic).size(rems(1.25)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.deck.menu_open = false;
                                match i {
                                    0 => {
                                        this.details = None;
                                        this.mods = None;
                                        cx.notify();
                                    }
                                    1 => this.toggle_downloads(cx),
                                    2 => this.toggle_friends(cx),
                                    3 => this.open_statistics(cx),
                                    4 => this.open_lan_share_modal(cx),
                                    5 => {
                                        this.menu = true;
                                        this.refresh_steam_shader_settings(cx);
                                        this.desktop_pad.enter_settings();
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
                            .border_2()
                            .border_color(if is_focused {
                                rgba(theme::FOCUS_RING)
                            } else {
                                rgba(0x00000000)
                            })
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
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.request_power_action(action, window, cx);
                            }))
                    })),
            )
            .with_animation(
                ("deck-menu-in", menu_anim_seq),
                Animation::new(millis(200)).with_easing(ease_out_quint()),
                |panel, p| {
                    panel
                        .opacity(0.35 + 0.65 * p)
                        .ml(rems(-(1.0 - p) * 14.0))
                },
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

pub(crate) fn render_deck_topbar(
    access: u8,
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
        .px(rems(0.55))
        .gap(rems(0.25))
        .child(glyph_badge(family, Pad::LB).mr(rems(0.1)))
        .children(CONSOLE_TABS.into_iter().map(|(tab_access, ic, _)| {
            let active = tab_access == access;
            let o = nav_owner.clone();
            div()
                .id(("deck-tab", tab_access as usize))
                .size(rems(2.3))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(active, |d| d.bg(rgba(0xffffff2c)))
                .when(!active, |d| d.hover(|s| s.bg(rgba(0xffffff18))))
                .child(icon(ic).size(rems(1.25)).text_color(if active {
                    rgb(theme::TEXT_HI)
                } else {
                    rgb(theme::TEXT_MID)
                }))
                .on_click(move |_, _, cx| {
                    o.update(cx, |this, cx| this.set_console_access(tab_access, cx))
                        .ok();
                })
        }))
        .child(glyph_badge(family, Pad::RB).ml(rems(0.1)));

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
                    this.open_pad_search(window, cx);
                })
                .ok();
        });

    let filter_pill = pill()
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
        .child(icon("filters").size(rems(1.15)).when(has_active_filters, |i| {
            i.text_color(rgb(theme::ACCENT_HI))
        }))
        .child(glyph_badge(family, Pad::X))
        .on_click(move |_, _, cx| {
            filter_owner
                .update(cx, |this, cx| {
                    this.toggle_filters(cx);
                })
                .ok();
        });

    let sys_pill = pill()
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.6))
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
                        o.update(cx, |this, cx| this.toggle_deck_qam(cx)).ok();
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
                    o.update(cx, |this, cx| this.toggle_deck_qam(cx)).ok();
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
                        o.update(cx, |this, cx| this.toggle_deck_qam(cx)).ok();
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
                        .update(cx, |this, cx| this.toggle_deck_qam(cx))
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
                    if this.deck.menu_open {
                        this.deck.menu_anim_seq = this.deck.menu_anim_seq.wrapping_add(1);
                    }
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
                .gap(rems(0.5))
                .child(left_nav)
                .child(search_pill)
                .child(filter_pill),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .child(sys_pill)
                .child(menu_pill),
        )
}

fn logo_rems(logo: &RenderImage, max_w: f32, max_h: f32) -> (f32, f32) {
    let sz = logo.size(0);
    let ratio = (sz.width.0 as f32 / sz.height.0.max(1) as f32).clamp(0.4, 8.);
    let h = max_h.min(max_w / ratio);
    (h * ratio, h)
}

#[cfg(test)]
mod tests {
    use super::step_access;

    #[test]
    fn console_tabs_step_cyclically_across_all_five_sections() {
        assert_eq!(step_access(0, 1), 1);
        assert_eq!(step_access(0, -1), 4);
        assert_eq!(step_access(4, 1), 0);
        assert_eq!(step_access(2, -1), 1);
    }
}
