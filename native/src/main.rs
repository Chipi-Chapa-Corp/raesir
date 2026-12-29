#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use raesir_backend::model::{Os, Report};
use game_activity::{PlayButton, game_action_button};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{
    EditableTextState, StringStorage, TextChanged,
    actions::{DEFAULT_INPUT_CONTEXT, default_bindings},
};
use library::{CompatibilityBadge, Game};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
    time::Instant,
};

actions!(raesir, [ClearSearch]);

mod app_shell;
mod artwork;
mod backdrop;
mod backend;
mod compatibility;
mod console;
mod controller;
mod desktop_pad;
mod details;
mod diagnostics_ui;
mod downloads;
mod eac_ui;
mod friends_ui;
mod game_activity;
mod game_settings_ui;
mod gamepad;
mod lan_share_ui;
mod launch_settings_ui;
mod header;
mod icons;
mod library;
mod library_tools_ui;
mod mangohud_ui;
mod nexus_account;
mod overlay_ui;
mod proton_ui;
mod providers_ui;
mod recent;
mod replay_game_settings_ui;
mod replay_ui;
mod saves_ui;
mod settings_ui;
mod sideload_ui;
mod stats_card_export;
mod stats_ui;
mod storage_ui;
mod sync_ui;
mod theme;
mod tray;
mod video;
mod views;
use header::{Header, HeaderState, action_button, pill};
use icons::{icon, system_icon};

mod mods;
mod smooth_scroll;
use smooth_scroll::SmoothWheel;
#[cfg(feature = "benchmark")]
mod benchmark;

const STORES: [&str; 10] = [
    "steam",
    "epic",
    "epic_v2",
    "gog",
    "ea",
    "ubisoft",
    "xbox",
    "wargaming",
    "sideload",
    "emulated",
];
const STORE_NAMES: [&str; 10] = [
    "Steam",
    "Epic Games",
    "Epic Games v2",
    "GOG",
    "EA",
    "Ubisoft Connect",
    "Xbox",
    "Wargaming",
    "Sideloaded",
    "Emulated",
];
const CARD_TITLE_HEIGHT: f32 = 4.;
const CARD_TITLE_FONT_SIZE: f32 = 1.125;
const CARD_TITLE_OVERLAP: f32 = 0.08;
const CARD_POSTER_RATIO: f32 = 1.5;

#[derive(Clone)]
enum UninstallTarget {
    Game(String),
    RemoveSideload(String),
    Provider(raesir_backend::providers::ProviderId),
}

struct Launcher {
    backend: Arc<backend::Backend>,
    shell: app_shell::SharedShell,
    report: Option<Arc<Report>>,
    host: Os,
    viewport_height: f32,
    starting: bool,
    closing: bool,
    pending_launch: Option<String>,
    app_update: Option<app_shell::AppUpdateState>,
    app_update_task: Option<Task<()>>,
    load_error: Option<String>,
    load_task: Option<Task<()>>,
    ferestre_task: Option<(library::FerestreSetup, Task<()>)>,
    ferestre_cli_checked: Option<Instant>,
    providers_open: bool,
    providers_scroll: ScrollHandle,
    provider_task: Option<(
        raesir_backend::providers::ProviderId,
        crate::providers_ui::ProviderAction,
        Task<()>,
    )>,
    gog_sign_in_open: bool,
    gog_code_input: Entity<EditableTextState>,
    retro_sign_in_open: bool,
    retro_user_input: Entity<EditableTextState>,
    retro_pass_input: Entity<EditableTextState>,
    retro_key_input: Entity<EditableTextState>,
    retro_hardcore_draft: bool,
    retro_sync_draft: bool,
    retro_task: Option<Task<()>>,
    detected_emulators: Vec<raesir_backend::emulation::DetectedEmulator>,
    emulator_setups: HashMap<String, raesir_backend::emulation::EmulatorSetupStatus>,
    emulators_detecting: bool,
    emulator_task: Option<(String, providers_ui::ProviderAction, Task<()>)>,
    emulator_steam_syncing: bool,
    emulators_catalog_open: bool,
    eac_modal: Option<eac_ui::EacModalState>,
    eac_task: Option<Task<()>>,
    stats_modal: Option<stats_ui::StatsModalState>,
    game_settings: Option<game_settings_ui::GameSettingsState>,
    proton_modal: Option<proton_ui::ProtonModalState>,
    proton_fetch_task: Option<Task<()>>,
    mangohud_modal: Option<mangohud_ui::MangoHudModalState>,
    game_settings_modal: Option<launch_settings_ui::GameSettingsModalState>,
    diagnostic_banner: Option<raesir_backend::diagnostics::DiagnosticReport>,
    diagnostic_log_text: Option<diagnostics_ui::DiagnosticLogText>,
    diagnostic_log_open: bool,
    diagnostic_fixing: bool,
    replay_modal_open: bool,
    replay_scroll: ScrollHandle,
    replay_capability: Option<raesir_backend::replay::backend::BackendCapability>,
    replay_probe_task: Option<Task<()>>,
    overlay_modal_open: bool,
    replay_game_settings: Option<Arc<raesir_backend::model::LibraryGame>>,
    replay_game_settings_scroll: ScrollHandle,
    overlay: overlay_ui::OverlayRuntime,
    friends_panel: friends_ui::FriendsPanelState,
    social: raesir_backend::steam::social::SocialSnapshot,
    _social_task: Task<()>,
    sideload_modal: Option<sideload_ui::SideloadModal>,
    saves_modal: Option<saves_ui::SavesModalState>,
    sync_modal: Option<sync_ui::SyncModalState>,
    lan_share_modal: Option<lan_share_ui::LanShareModalState>,
    lan_share_pending: Vec<raesir_backend::lan_share::CommandJob>,
    lan_share_watch_task: Option<Task<()>>,
    storage_modal: Option<storage_ui::StorageModalState>,
    periodic_saves: HashMap<String, raesir_backend::saves::periodic::PeriodicBackups>,
    nexus_account: nexus_account::NexusAccount,
    uri_handlers_registered: bool,
    uri_inbox_watching: bool,
    _activation: Subscription,
    last_refresh: Instant,
    pending_action: Option<String>,
    game_activity: HashMap<String, game_activity::GameSession>,
    game_activity_task: Option<Task<()>>,
    shader_skips: HashMap<String, Arc<std::sync::atomic::AtomicBool>>,
    steam_shaders: Option<raesir_backend::steam_shader::ShaderSettings>,
    steam_shaders_busy: bool,
    window: AnyWindowHandle,
    download_operations: HashMap<String, raesir_backend::steam_control::Progress>,
    download_rates: downloads::DownloadRates,
    downloads_watching: bool,
    mods_watching: bool,
    mod_update_task: Option<Task<()>>,
    game_update_task: Option<Task<()>>,
    game_update_notice: Option<String>,
    mod_update_notice: Option<String>,
    downloads_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    filters_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    settings_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    download_rows: ListState,
    downloads_open: bool,
    downloads_visible: HashSet<String>,
    download_failures_seen: HashMap<String, raesir_backend::steam_control::Progress>,
    download_failures_dismissed: HashMap<String, raesir_backend::steam_control::Progress>,
    game_menu: Option<(String, Point<Pixels>)>,
    details: Option<Entity<details::DetailsPage>>,
    mods: Option<Entity<mods::ModBrowser>>,
    confirm: Option<UninstallTarget>,
    artwork_pending: HashMap<String, artwork::Job>,
    artwork_attempted: HashSet<String>,
    artwork_cache: artwork::Cache,
    compatibility: compatibility::Ratings,
    games: Vec<Game>,
    store_games: Vec<Game>,
    store_listings: HashMap<String, raesir_backend::store_search::StoreListing>,
    store_loading: bool,
    store_error: Option<String>,
    store_search_task: Option<Task<()>>,
    store_search_key: Option<(u8, String, Vec<String>)>,
    store_claim_task: Option<(String, Task<()>)>,
    steam_claim_available: bool,
    epic_v2_checkout_available: bool,
    search: Entity<EditableTextState>,
    _search_subscription: Subscription,
    header: Entity<Header>,
    header_state: HeaderState,
    visible: Vec<usize>,
    matching_games: Vec<usize>,
    rows: ListState,
    columns: usize,
    store: Option<usize>,
    status: u8,
    previous_status: Option<u8>,
    os: u8,
    access: u8,
    verification: Option<CompatibilityBadge>,
    saved_filters: backend::LibraryFilters,
    query: String,
    focus: FocusHandle,
    notice: Option<String>,
    notice_task: Option<Task<()>>,
    menu: bool,
    filters_open: bool,
    personal_games: BTreeMap<String, raesir_backend::sync::merge::PersonalGame>,
    custom_tierlists: BTreeMap<String, raesir_backend::sync::SyncTierlist>,
    personal_filters: library::PersonalFilters,
    library_sort: library::LibrarySort,
    view_mode: library::LibraryViewMode,
    duplicate_alts: HashMap<usize, Vec<usize>>,
    selected_keys: HashSet<String>,
    steam_collections_syncing: bool,
    quick_launch: Option<library_tools_ui::QuickLaunchState>,
    what_to_play: Option<library_tools_ui::WhatToPlayState>,
    tierlist: Option<library_tools_ui::TierlistState>,
    settings_section: settings_ui::SettingsSection,
    settings_scroll: ScrollHandle,
    gamemode_busy: bool,
    syncing: bool,
    sync_task: Option<Task<()>>,
    ignored_partitions: HashSet<String>,
    remember_partitions: HashMap<String, bool>,
    zoom: f32,
    wheel: SmoothWheel,
    wheel_needs_sync: bool,
    frame_pending: bool,
    row_height: f32,
    card_tilt: views::CardTilt,
    console_mode: bool,
    deck: console::deck_mode::DeckState,
    pad_search_open: bool,
    desktop_pad: desktop_pad::DesktopPadState,
    osk: Option<console::osk::OskState>,
    gamepad_family: gamepad::GlyphFamily,
    gamepad_reader: Option<gamepad::GamepadReader>,
    _gamepad_task: Option<Task<()>>,
}

impl Launcher {
    fn new(
        backend: Arc<backend::Backend>,
        shell: app_shell::SharedShell,
        start_console: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        #[cfg(feature = "benchmark")]
        benchmark::start(window, cx);
        let zoom = backend.zoom();
        let mut saved_filters = backend.filters();
        saved_filters.access = 2;
        let backend::LibraryFilters {
            status: restored_status,
            os,
            store,
            access,
            verification,
        } = saved_filters;
        let (status, previous_status) = if os != 0 {
            (1, (restored_status != 1).then_some(restored_status))
        } else {
            (restored_status, None)
        };
        let host = Os::host();
        let show_verification = host == Os::Linux || backend.always_show_linux_compatibility();
        let show_drives = backend.always_show_drive_filter();
        window.set_rem_size(px(zoom));
        eprintln!("GPU: {:?}", window.gpu_specs());
        cx.on_release_in(window, |this, window, _| {
            this.card_tilt.drop_all(window);
            this.artwork_cache.clear(window);
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let gog_code_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let retro_user_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let retro_pass_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let retro_key_input = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let search_subscription = cx.subscribe(&search, |this, search, _: &TextChanged, cx| {
            this.query = search.read(cx).as_str().to_owned();
            if this.in_store_mode() {
                this.trigger_store_search(280, cx);
                cx.notify();
            } else {
                this.filter(cx);
            }
        });
        let visible_stores = backend.visible_stores();
        let store = store.filter(|i| visible_stores.len() > 1 && visible_stores.contains(i));
        let personal_games = backend.personal_games();
        let custom_tierlists = backend.tierlists();
        let header_state = HeaderState {
            store,
            visible_stores,
            status,
            os,
            access,
            verification,
            show_verification,
            show_drives,
            sort: library::LibrarySort::default(),
            view_mode: library::LibraryViewMode::default(),
            personal: library::PersonalFilters::default(),
            query: String::new(),
            menu: false,
            filters_open: false,
            stats_open: false,
            tierlist_open: false,
            what_to_play_open: false,
            friends_open: false,
            friends_online: None,
            friends_attention: 0,
            syncing: false,
            downloads: None,
            downloads_open: false,
            add_modal_open: false,
            focused: None,
            controls_pill: start_console.then_some(gamepad::GlyphFamily::default()),
            console_mode: start_console,
            system_status: raesir_backend::overlay::system::SystemStatus::default(),
            gamepad_family: gamepad::GlyphFamily::host_default(),
            zoom,
            viewport: f32::from(window.viewport_size().width),
        };
        let owner = cx.weak_entity();
        let downloads_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let filters_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let settings_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let header = cx.new(|cx| {
            let search_focus = search.focus_handle(cx);
            Header {
                state: header_state.clone(),
                owner,
                downloads_bounds: downloads_bounds.clone(),
                filters_bounds: filters_bounds.clone(),
                settings_bounds: settings_bounds.clone(),
                search: search.clone(),
                _focus_subscriptions: [
                    cx.on_focus(&search_focus, window, |_, _, cx| cx.notify()),
                    cx.on_blur(&search_focus, window, |_, _, cx| cx.notify()),
                ],
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.sync_active_social_chat(active);
            if let Some(reader) = &this.gamepad_reader {
                reader.set_paused(!active);
            }
            if active {
                this.refresh_on_focus(cx);
            }
        });
        let (gamepad_reader, gamepad_task) = match gamepad::GamepadReader::start() {
            Some((reader, mut rx)) => {
                let task = cx.spawn_in(window, async move |this, cx| {
                    use futures::StreamExt;
                    while let Some(event) = rx.next().await {
                        let ok = this
                            .update_in(cx, |launcher, window, cx| {
                                launcher.on_gamepad_event(event, window, cx);
                            })
                            .is_ok();
                        if !ok {
                            break;
                        }
                    }
                });
                (Some(reader), Some(task))
            }
            None => (None, None),
        };
        let uri_handlers_registered = backend.mod_uri_handlers_enabled();
        let initial_social = backend.social_snapshot();
        let social_backend = backend.clone();
        let mut launcher = Self {
            backend,
            shell,
            report: None,
            host,
            viewport_height: f32::from(window.viewport_size().height),
            starting: true,
            closing: false,
            pending_launch: None,
            app_update: None,
            app_update_task: None,
            load_error: None,
            load_task: None,
            ferestre_task: None,
            ferestre_cli_checked: None,
            providers_open: false,
            providers_scroll: ScrollHandle::new(),
            provider_task: None,
            gog_sign_in_open: false,
            gog_code_input,
            retro_sign_in_open: false,
            retro_user_input,
            retro_pass_input,
            retro_key_input,
            retro_hardcore_draft: true,
            retro_sync_draft: true,
            retro_task: None,
            detected_emulators: Vec::new(),
            emulator_setups: HashMap::new(),
            emulators_detecting: false,
            emulator_task: None,
            emulator_steam_syncing: false,
            emulators_catalog_open: false,
            eac_modal: None,
            eac_task: None,
            stats_modal: None,
            game_settings: None,
            proton_modal: None,
            proton_fetch_task: None,
            mangohud_modal: None,
            game_settings_modal: None,
            diagnostic_banner: None,
            diagnostic_log_text: None,
            diagnostic_log_open: false,
            diagnostic_fixing: false,
            replay_modal_open: false,
            replay_scroll: ScrollHandle::new(),
            replay_capability: None,
            replay_probe_task: None,
            overlay_modal_open: false,
            replay_game_settings: None,
            replay_game_settings_scroll: ScrollHandle::new(),
            overlay: overlay_ui::OverlayRuntime::default(),
            friends_panel: friends_ui::FriendsPanelState::new(cx),
            social: initial_social,
            _social_task: {
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(450))
                            .await;
                        let sb = social_backend.clone();
                        let (snap, notifications) = cx
                            .background_executor()
                            .spawn(async move {
                                (sb.social_snapshot(), sb.drain_social_notifications())
                            })
                            .await;
                        let ok = this
                            .update(cx, |this, cx| {
                                let mut changed = this.social.version != snap.version;
                                if changed {
                                    let prev_count = this
                                        .friends_panel
                                        .selected_friend
                                        .and_then(|fid| this.social.chats.get(&fid))
                                        .map(Vec::len)
                                        .unwrap_or(0);
                                    this.social = snap;
                                    if this.social.connected {
                                        this.friends_panel.starting_steam_until = None;
                                    }
                                    let next_count = this
                                        .friends_panel
                                        .selected_friend
                                        .and_then(|fid| this.social.chats.get(&fid))
                                        .map(Vec::len)
                                        .unwrap_or(0);
                                    if next_count > prev_count {
                                        this.friends_panel.chat_scroll.scroll_to_bottom();
                                    }
                                }
                                if !notifications.is_empty() {
                                    changed = true;
                                    for notif in notifications {
                                        match notif {
                                            raesir_backend::steam::social::SocialNotification::FriendMessage {
                                                friend_id,
                                                friend_name,
                                                text,
                                            } => {
                                                let viewing = this.friends_panel.open
                                                    && this.friends_panel.selected_friend
                                                        == Some(friend_id);
                                                if viewing {
                                                    this.backend.social_ack_read(friend_id);
                                                    this.social = this.backend.social_snapshot();
                                                } else {
                                                    this.push_overlay_toast(
                                                        raesir_backend::overlay::state::ToastKind::FriendMessage,
                                                        friend_name,
                                                        Some(text),
                                                        cx,
                                                    );
                                                }
                                            }
                                            raesir_backend::steam::social::SocialNotification::GameInvite {
                                                invite,
                                            } => {
                                                let game = invite
                                                    .game_name
                                                    .clone()
                                                    .unwrap_or_else(|| format!("Steam App {}", invite.appid));
                                                this.push_overlay_toast(
                                                    raesir_backend::overlay::state::ToastKind::GameInvite,
                                                    format!("{} invited you", invite.friend_name),
                                                    Some(game),
                                                    cx,
                                                );
                                            }
                                        }
                                    }
                                }
                                if changed {
                                    cx.notify();
                                }
                            })
                            .is_ok();
                        if !ok {
                            break;
                        }
                    }
                })
            },
            sideload_modal: None,
            saves_modal: None,
            sync_modal: None,
            lan_share_modal: None,
            lan_share_pending: Vec::new(),
            lan_share_watch_task: None,
            storage_modal: None,
            periodic_saves: HashMap::new(),
            nexus_account: Default::default(),
            uri_handlers_registered,
            uri_inbox_watching: false,
            _activation: activation,
            last_refresh: Instant::now(),
            pending_action: None,
            game_activity: HashMap::new(),
            game_activity_task: None,
            shader_skips: HashMap::new(),
            steam_shaders: None,
            steam_shaders_busy: false,
            window: window.window_handle(),
            download_operations: HashMap::new(),
            download_rates: downloads::DownloadRates::default(),
            downloads_watching: false,
            mods_watching: false,
            mod_update_task: None,
            game_update_task: None,
            game_update_notice: None,
            mod_update_notice: None,
            downloads_bounds,
            filters_bounds,
            settings_bounds,
            download_rows: ListState::new(0, ListAlignment::Top, px(600.)),
            downloads_open: false,
            downloads_visible: HashSet::new(),
            download_failures_seen: HashMap::new(),
            download_failures_dismissed: HashMap::new(),
            game_menu: None,
            details: None,
            mods: None,
            confirm: None,
            artwork_pending: HashMap::new(),
            artwork_attempted: HashSet::new(),
            artwork_cache: artwork::Cache::default(),
            compatibility: compatibility::Ratings::default(),
            games: vec![],
            store_games: vec![],
            store_listings: HashMap::new(),
            store_loading: false,
            store_error: None,
            store_search_task: None,
            store_search_key: None,
            store_claim_task: None,
            steam_claim_available: false,
            epic_v2_checkout_available: false,
            search,
            _search_subscription: search_subscription,
            header,
            header_state,
            visible: vec![],
            matching_games: vec![],
            rows: ListState::new(31, ListAlignment::Top, px(300.)),
            columns: 8,
            store,
            status,
            previous_status,
            os,
            access,
            verification,
            saved_filters,
            query: String::new(),
            focus,
            notice: None,
            notice_task: None,
            menu: false,
            filters_open: false,
            personal_games,
            custom_tierlists,
            personal_filters: library::PersonalFilters::default(),
            library_sort: library::LibrarySort::default(),
            view_mode: library::LibraryViewMode::default(),
            duplicate_alts: HashMap::new(),
            selected_keys: HashSet::new(),
            steam_collections_syncing: false,
            quick_launch: None,
            what_to_play: None,
            tierlist: None,
            settings_section: settings_ui::SettingsSection::default(),
            settings_scroll: ScrollHandle::new(),
            gamemode_busy: false,
            syncing: false,
            sync_task: None,
            ignored_partitions: HashSet::new(),
            remember_partitions: HashMap::new(),
            zoom,
            wheel: SmoothWheel::default(),
            wheel_needs_sync: true,
            frame_pending: false,
            row_height: 0.,
            card_tilt: views::CardTilt::default(),
            console_mode: start_console,
            deck: console::deck_mode::DeckState::default(),
            pad_search_open: false,
            desktop_pad: {
                let mut pad = desktop_pad::DesktopPadState::default();
                if start_console {
                    pad.show();
                }
                pad
            },
            osk: None,
            gamepad_family: gamepad::GlyphFamily::host_default(),
            gamepad_reader,
            _gamepad_task: gamepad_task,
        };
        if start_console {
            launcher.start_deck_status_polling(cx);
        }
        if std::env::var_os("RAESIR_EAC_FIXTURE").is_some() {
            launcher.open_eac_setup(cx);
        }
        launcher.maybe_auto_install_gamemode(cx);
        launcher
    }

    pub(crate) fn toggle_filters(&mut self, cx: &mut Context<Self>) {
        self.filters_open = !self.filters_open;
        if self.filters_open && (self.console_mode || self.desktop_pad.visible) {
            self.desktop_pad.enter_filters();
        }
        cx.notify();
    }

    pub(crate) fn reset_extra_filters(&mut self, cx: &mut Context<Self>) {
        self.store = None;
        self.verification = None;
        self.status = 0;
        self.os = 0;
        self.previous_status = None;
        self.personal_filters = library::PersonalFilters::default();
        self.library_sort = library::LibrarySort::default();
        self.filter(cx);
    }

    pub(crate) fn has_modal_open(&self) -> bool {
        self.menu
            || self.providers_open
            || self.eac_modal.is_some()
            || self.stats_modal.is_some()
            || self.game_settings.is_some()
            || self.proton_modal.is_some()
            || self.mangohud_modal.is_some()
            || self.game_settings_modal.is_some()
            || self.diagnostic_log_open
            || self.replay_modal_open
            || self.overlay_modal_open
            || self.friends_panel.open
            || self.replay_game_settings.is_some()
            || self.sideload_modal.is_some()
            || self.saves_modal.is_some()
            || self.sync_modal.is_some()
            || self.lan_share_modal.is_some()
            || !self.lan_share_pending.is_empty()
            || self.storage_modal.is_some()
            || self.tierlist.is_some()
            || self.downloads_open
            || self.game_menu.is_some()
            || self.confirm.is_some()
            || self.quick_launch.is_some()
            || self.what_to_play.is_some()
            || self.tierlist.is_some()
    }

    pub(crate) fn in_store_mode(&self) -> bool {
        matches!(self.access, 3 | 4)
    }

    pub(crate) fn in_discounts_mode(&self) -> bool {
        self.access == 4
    }

    pub(crate) fn show_linux_compatibility(&self) -> bool {
        self.host == Os::Linux || self.backend.always_show_linux_compatibility()
    }

    pub(crate) fn show_drive_filter(&self) -> bool {
        self.backend.always_show_drive_filter()
            || library::has_other_drive_games(&self.games, self.host)
    }

    pub(crate) fn select_os_filter(&mut self, next: u8, cx: &mut Context<Self>) {
        if next != 0 {
            if self.os == 0 {
                self.previous_status = Some(self.status);
            }
            self.status = 1;
        } else if self.os != 0 {
            if let Some(previous) = self.previous_status.take() {
                self.status = previous;
            }
        }
        self.os = next;
        self.filter(cx);
    }

    pub(crate) fn sync_drive_filter_visibility(&mut self, cx: &mut Context<Self>) {
        if !self.show_drive_filter() && self.os != 0 {
            self.select_os_filter(0, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn sync_linux_compatibility_visibility(&mut self, cx: &mut Context<Self>) {
        if self.show_linux_compatibility() {
            compatibility::load_cached(self, cx);
        } else if self.verification.is_some() {
            self.verification = None;
        }
        if let Some(page) = &self.details {
            page.update(cx, |page, cx| page.update_compatibility(self, cx));
        }
        self.filter(cx);
    }

    pub(crate) fn active_games(&self) -> &[Game] {
        if self.in_store_mode() {
            &self.store_games
        } else {
            &self.games
        }
    }

    pub(crate) fn active_games_mut(&mut self) -> &mut [Game] {
        if self.in_store_mode() {
            &mut self.store_games
        } else {
            &mut self.games
        }
    }

    fn focus_search_from_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.closing
            || self.confirm.is_some()
            || self.eac_modal.is_some()
            || self.providers_open
            || is_text_input_focused(window)
        {
            return false;
        }
        if let Some(mods) = &self.mods {
            let focused =
                mods.update(cx, |mods, cx| mods.focus_search_from_shortcut(window, cx));
            if focused && self.menu {
                self.menu = false;
                cx.notify();
            }
            return focused;
        }
        if self.details.is_some() || self.search.focus_handle(cx).is_focused(window) {
            return false;
        }
        self.menu = false;
        self.game_menu = None;
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
        true
    }

    fn store_search_targets(&self) -> Vec<String> {
        let targets: Vec<String> = if let Some(store) = self.store {
            vec![STORES[store].to_owned()]
        } else {
            self.backend
                .visible_stores()
                .into_iter()
                .map(|i| STORES[i].to_owned())
                .collect()
        };
        targets
            .into_iter()
            .filter(|store| !matches!(store.as_str(), "sideload" | "emulated"))
            .collect()
    }

    pub(crate) fn trigger_store_search(&mut self, debounce_ms: u64, cx: &mut Context<Self>) {
        if !self.in_store_mode() || self.closing {
            return;
        }
        let query = self.query.trim().to_owned();
        let targets = self.store_search_targets();
        if targets.is_empty() {
            self.store_search_task = None;
            self.store_search_key = None;
            self.store_loading = false;
            self.store_error = None;
            self.store_games.clear();
            self.store_listings.clear();
            self.matching_games.clear();
            self.visible.clear();
            self.reset_rows();
            cx.notify();
            return;
        }
        let mode = self.access;
        let request_key = (mode, query.clone(), targets.clone());
        if self.store_search_key.as_ref() == Some(&request_key)
            && (self.store_loading || !self.store_games.is_empty() || self.store_error.is_some())
        {
            return;
        }
        if self.store_search_key.as_ref().is_some_and(|(m, _, _)| *m != mode) {
            self.store_games.clear();
            self.store_listings.clear();
            self.matching_games.clear();
            self.visible.clear();
        }
        self.store_search_key = Some(request_key.clone());
        self.store_loading = true;
        self.store_error = None;
        let backend = self.backend.clone();
        self.store_search_task = Some(cx.spawn(async move |this, cx| {
            if debounce_ms > 0 {
                cx.background_executor().timer(millis(debounce_ms)).await;
            }
            let search_query = query.clone();
            let search_targets = targets.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if mode == 4 {
                        backend.search_discounts(&search_query, &search_targets)
                    } else {
                        backend.search_stores(&search_query, &search_targets)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.store_search_key.as_ref() != Some(&request_key) {
                    return;
                }
                this.store_loading = false;
                this.store_search_task = None;
                match result {
                    Ok(response) => {
                        this.store_games.clear();
                        this.store_listings.clear();
                        for listing in response.listings {
                            let key = listing.primary.key.clone();
                            if let Some(game) = Game::new(listing.primary.clone()) {
                                this.store_listings.insert(key, listing);
                                this.store_games.push(game);
                            }
                        }
                        if this.store_games.is_empty() && !response.warnings.is_empty() {
                            this.store_error = Some(response.warnings.join(" · "));
                        } else {
                            this.store_error = None;
                        }
                        if this.in_store_mode() {
                            this.matching_games = (0..this.store_games.len()).collect();
                            this.visible = this.sorted_matches();
                            this.compatibility.scan_offset = 0;
                            compatibility::request_filtered(this, cx);
                            this.reset_rows();
                        }
                    }
                    Err(error) => {
                        this.store_error = Some(error);
                        this.store_games.clear();
                        this.store_listings.clear();
                        if this.in_store_mode() {
                            this.matching_games.clear();
                            this.visible.clear();
                            this.reset_rows();
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        if self.store_games.is_empty() {
            self.reset_rows();
        }
        cx.notify();
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        if self.store.is_some_and(|store| STORES[store] == "xbox")
            && self.status == 1
            && self.access == 1
        {
            self.access = 0;
        }
        let filters = backend::LibraryFilters {
            status: self.status,
            os: self.os,
            store: self.store,
            access: self.access,
            verification: self.verification,
        };
        if filters != self.saved_filters {
            self.saved_filters = filters;
            self.backend.set_filters(filters);
            let backend = self.backend.clone();
            cx.background_executor()
                .spawn(async move { backend.save_ui() })
                .detach();
        }
        if self.in_store_mode() {
            self.matching_games = (0..self.store_games.len()).collect();
            self.duplicate_alts.clear();
            self.visible = self.sorted_matches();
            self.compatibility.scan_offset = 0;
            compatibility::request_filtered(self, cx);
            self.reset_rows();
            self.trigger_store_search(0, cx);
            cx.notify();
            return;
        }
        self.matching_games = self.matching_games_for_filters();
        let sorted = self.sorted_matches();
        let (deduped, alts) = self.maybe_dedupe_cross_store(sorted);
        self.duplicate_alts = alts;
        self.visible = deduped;
        self.compatibility.scan_offset = 0;
        compatibility::request_filtered(self, cx);
        self.reset_rows();
        cx.notify();
    }

    fn maybe_dedupe_cross_store(&self, sorted: Vec<usize>) -> (Vec<usize>, HashMap<usize, Vec<usize>>) {
        let scope = self.library_scope();
        if self.store.is_some() || matches!(scope, 2 | 3) {
            return (sorted, HashMap::new());
        }
        library::dedupe_cross_store(sorted, &self.games)
    }

    fn matching_games_for_filters(&self) -> Vec<usize> {
        let mut matches = library::matching_games_with_personal(
            &self.games,
            &self.query.trim().to_lowercase(),
            self.saved_filters,
            &self.personal_filters,
            &self.personal_games,
            self.host,
        );
        if self.active_verification().is_some() {
            library::sort_matches(
                &mut matches,
                &self.games,
                self.library_scope(),
                self.host,
                |_| false,
            );
        }
        matches
    }

    fn refresh_title_matches(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let matching_games = self.matching_games_for_filters();
        if matching_games != self.matching_games {
            self.matching_games = matching_games;
            self.compatibility.scan_offset = 0;
            compatibility::request_filtered(self, cx);
            if self.active_verification().is_none()
                && self.rows.logical_scroll_top().item_ix > 0
            {
                let scope = self.library_scope();
                let visible = library::merge_visible_preserving_order(
                    &self.visible,
                    &self.matching_games,
                    |index| self.games[index].installed(scope, self.host) != 0,
                );
                self.apply_visible_matches(visible);
            } else {
                self.update_visible_matches();
            }
        }
        cx.notify();
    }

    fn active_verification(&self) -> Option<CompatibilityBadge> {
        self.verification
            .filter(|_| self.show_linux_compatibility())
    }

    fn sorted_matches(&self) -> Vec<usize> {
        let selected = self.active_verification();
        let show_compat = self.show_linux_compatibility();
        if self.in_store_mode() {
            let wishlist_only = self.in_discounts_mode() && self.personal_filters.wishlist_only;
            return self
                .matching_games
                .iter()
                .copied()
                .filter(|&i| {
                    let g = self.store_games.get(i);
                    let wish_ok = !wishlist_only
                        || g.and_then(|game| self.store_listings.get(&game.source.key))
                            .is_some_and(|l| l.is_wishlisted());
                    wish_ok
                        && selected.is_none_or(|badge| {
                            g.is_some_and(|g| self.compatibility.matches_badge(g, show_compat, badge))
                        })
                })
                .collect();
        }
        let mut visible: Vec<_> = self
            .matching_games
            .iter()
            .copied()
            .filter(|&i| {
                selected.is_none_or(|badge| {
                    self.compatibility.matches_badge(&self.games[i], show_compat, badge)
                })
            })
            .collect();
        let backend = &self.backend;
        library::sort_with_mode(
            &mut visible,
            &self.games,
            self.library_sort,
            &self.query,
            self.library_scope(),
            self.host,
            &self.personal_games,
            |game| {
                self.compatibility
                    .matches_badge(game, show_compat, CompatibilityBadge::Tick)
            },
            |game| {
                backend
                    .cached_hltb(&game.source)
                    .flatten()
                    .filter(|e| e.main_story > 0.0)
                    .map(|e| e.main_story as f32)
            },
            |game| {
                backend.cached_details(&game.source).and_then(|d| {
                    d.metacritic
                        .as_ref()
                        .map(|c| c.score)
                        .or_else(|| d.opencritic.as_ref().map(|o| o.score))
                })
            },
            |game| backend.cached_disk_size(&game.source),
        );
        visible
    }

    fn update_visible_matches(&mut self) {
        let sorted = self.sorted_matches();
        let (visible, alts) = if self.in_store_mode() {
            (sorted, HashMap::new())
        } else {
            self.maybe_dedupe_cross_store(sorted)
        };
        self.duplicate_alts = alts;
        self.apply_visible_matches(visible);
    }

    fn apply_visible_matches(&mut self, visible: Vec<usize>) {
        if visible != self.visible {
            let mut scroll = self.rows.logical_scroll_top();
            if scroll.item_ix > 0
                && let Some(anchor) = self.visible.get((scroll.item_ix - 1) * self.columns)
                && let Some(index) = visible.iter().position(|index| index == anchor)
            {
                scroll.item_ix = 1 + index / self.columns;
            }
            self.visible = visible;
            self.reset_rows();
            self.rows.scroll_to(scroll);
            self.wheel_needs_sync = true;
        }
    }

    fn library_scope(&self) -> u8 {
        if self.query.trim().is_empty() {
            self.os
        } else {
            0
        }
    }

    pub(crate) fn feedback(
        &self,
        sound: console::feedback::UiSound,
        haptic: gamepad::HapticCue,
    ) {
        if self.console_mode || self.desktop_pad.visible {
            if self.backend.console_sounds() {
                console::feedback::play_ui_sound(sound);
            }
            if self.backend.console_haptics()
                && let Some(reader) = &self.gamepad_reader
            {
                reader.rumble(haptic);
            }
        }
    }

    pub(crate) fn toggle_console_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.console_mode = !self.console_mode;
        if self.console_mode {
            self.desktop_pad.show();
            if self.backend.lan_share_status().running {
                self.ensure_lan_share_approval_watcher(cx);
            }
            self.start_deck_status_polling(cx);
            self.feedback(console::feedback::UiSound::Open, gamepad::HapticCue::Open);
        } else {
            self.osk = None;
            self.pad_search_open = false;
            self.deck.menu_open = false;
            self.deck.qam_open = false;
            self.deck.power_confirm = None;
            self.deck.play_hold = None;
            self.desktop_pad.hide();
        }
        self.rows.remeasure_items(0..1);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn open_pad_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pad_search_open = true;
        window.focus(&self.focus, cx);
        let current = self.query.clone();
        self.open_osk(
            if self.in_store_mode() {
                "Search stores"
            } else {
                "Search games"
            },
            console::osk::OskTarget::LibrarySearch,
            &current,
            cx,
        );
        self.feedback(console::feedback::UiSound::Open, gamepad::HapticCue::Open);
        cx.notify();
    }

    pub(crate) fn close_pad_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.osk = None;
        self.pad_search_open = false;
        self.search.update(cx, |s, cx| s.emplace("", cx));
        self.rows.remeasure_items(0..1);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn open_osk(
        &mut self,
        title: &str,
        target: console::osk::OskTarget,
        initial: &str,
        cx: &mut Context<Self>,
    ) {
        self.osk = Some(console::osk::OskState::new(title, target, initial));
        cx.notify();
    }

    pub(crate) fn apply_osk_action(
        &mut self,
        action: console::osk::OskAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use console::osk::{OskAction, OskTarget};
        let Some(target) = self.osk.as_ref().map(|o| (o.target.clone(), o.initial.clone())) else {
            return;
        };
        match action {
            OskAction::None => cx.notify(),
            OskAction::Changed(text) => {
                match target.0 {
                    OskTarget::LibrarySearch => {
                        self.search.update(cx, |s, cx| s.emplace(&text, cx));
                    }
                    OskTarget::ModSearch => {
                        if let Some(mods) = &self.mods {
                            mods.update(cx, |m, cx| m.set_search_query(&text, cx));
                        }
                    }
                    OskTarget::ModProfileName => {
                        if let Some(mods) = &self.mods {
                            mods.update(cx, |m, cx| m.set_profile_name(&text, cx));
                        }
                    }
                    OskTarget::WifiPassword { .. } => {}
                }
                cx.notify();
            }
            OskAction::Submit(text) => {
                self.osk = None;
                match target.0 {
                    OskTarget::LibrarySearch => {
                        self.pad_search_open = false;
                        self.search.update(cx, |s, cx| s.emplace(&text, cx));
                    }
                    OskTarget::ModSearch => {
                        if let Some(mods) = &self.mods {
                            mods.update(cx, |m, cx| {
                                m.set_search_query(&text, cx);
                                m.close_pad_search(window, cx);
                            });
                        }
                    }
                    OskTarget::ModProfileName => {
                        let console_mode = self.console_mode;
                        if let Some(mods) = &self.mods {
                            mods.update(cx, |m, cx| {
                                m.set_profile_name(&text, cx);
                                m.on_pad(gamepad::Pad::A, console_mode, window, cx);
                            });
                        }
                    }
                    OskTarget::WifiPassword { ssid } => {
                        self.connect_wifi_network(ssid, Some(text), cx);
                    }
                }
                window.focus(&self.focus, cx);
                cx.notify();
            }
            OskAction::Cancel => {
                self.osk = None;
                match target.0 {
                    OskTarget::LibrarySearch => {
                        self.pad_search_open = false;
                        self.search.update(cx, |s, cx| s.emplace(&target.1, cx));
                    }
                    OskTarget::ModSearch => {
                        if let Some(mods) = &self.mods {
                            mods.update(cx, |m, cx| {
                                m.set_search_query(&target.1, cx);
                                m.close_pad_search(window, cx);
                            });
                        }
                    }
                    OskTarget::ModProfileName => {
                        if let Some(mods) = &self.mods {
                            mods.update(cx, |m, cx| m.set_profile_name(&target.1, cx));
                        }
                    }
                    OskTarget::WifiPassword { .. } => {}
                }
                window.focus(&self.focus, cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn on_gamepad_event(
        &mut self,
        event: gamepad::PadEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            gamepad::PadEvent::Connected {
                family, plugged, ..
            } => {
                self.gamepad_family = family;
                if plugged && self.backend.console_on_connect() && !self.console_mode {
                    self.console_mode = true;
                    self.desktop_pad.show();
                    if self.backend.lan_share_status().running {
                        self.ensure_lan_share_approval_watcher(cx);
                    }
                    self.start_deck_status_polling(cx);
                }
                cx.notify();
            }
            gamepad::PadEvent::Disconnected { remaining } => {
                self.gamepad_family = remaining.map_or(gamepad::GlyphFamily::Xbox, |(_, f)| f);
                self.cancel_play_hold(cx);
                cx.notify();
            }
            gamepad::PadEvent::Press(pad) => {
                if !window.is_window_active() || self.closing {
                    return;
                }
                self.dispatch_pad(pad, window, cx);
            }
            gamepad::PadEvent::Release(pad) => {
                if !window.is_window_active() || self.closing {
                    return;
                }
                self.dispatch_pad_release(pad, cx);
            }
        }
    }

    pub(crate) fn dispatch_pad_release(
        &mut self,
        pad: gamepad::Pad,
        cx: &mut Context<Self>,
    ) {
        if pad == gamepad::Pad::A {
            self.finish_play_hold_as_tap(cx);
        }
    }

    pub(crate) fn dispatch_pad(
        &mut self,
        pad: gamepad::Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pad != gamepad::Pad::A {
            self.cancel_play_hold(cx);
        }
        if !self.lan_share_pending.is_empty() {
            match pad {
                gamepad::Pad::A => self.approve_next_lan_command(cx),
                gamepad::Pad::B => self.deny_next_lan_command(cx),
                _ => {}
            }
            return;
        }
        if let Some(osk) = self.osk.as_mut() {
            let action = osk.on_pad(pad);
            match &action {
                console::osk::OskAction::None => {
                    self.feedback(console::feedback::UiSound::Move, gamepad::HapticCue::Tick);
                }
                console::osk::OskAction::Changed(_) | console::osk::OskAction::Submit(_) => {
                    self.feedback(
                        console::feedback::UiSound::Confirm,
                        gamepad::HapticCue::Confirm,
                    );
                }
                console::osk::OskAction::Cancel => {
                    self.feedback(console::feedback::UiSound::Back, gamepad::HapticCue::Back);
                }
            }
            self.apply_osk_action(action, window, cx);
            return;
        }
        if self.console_mode && pad == gamepad::Pad::Select {
            if self.active_running_game().is_none() {
                self.toggle_deck_qam(cx);
            } else {
                self.toggle_overlay_window(cx);
            }
            return;
        }
        if self.console_mode && self.deck.qam_open {
            self.on_deck_qam_pad(pad, window, cx);
            return;
        }
        if self.console_mode && self.deck.menu_open {
            self.on_deck_menu_pad(pad, window, cx);
            return;
        }
        if self.handle_modal_pad(pad, window, cx) {
            return;
        }
        if self.console_mode && pad == gamepad::Pad::Start && self.mods.is_none() {
            self.deck.menu_open = true;
            self.deck.menu_focus = 0;
            self.deck.power_confirm = None;
            self.deck.menu_anim_seq = self.deck.menu_anim_seq.wrapping_add(1);
            self.feedback(console::feedback::UiSound::Open, gamepad::HapticCue::Open);
            cx.notify();
            return;
        }
        if let Some(mods) = self.mods.clone() {
            let console_mode = self.console_mode;
            match mods.update(cx, |m, cx| m.on_pad(pad, console_mode, window, cx)) {
                mods::ModPadOutcome::Handled => {}
                mods::ModPadOutcome::Close => {
                    self.mods = None;
                    window.focus(&self.focus, cx);
                    cx.notify();
                }
                mods::ModPadOutcome::LaunchModded(key) => {
                    self.action(key, "launch-modded", cx);
                }
                mods::ModPadOutcome::OpenOsk(target) => {
                    if self.console_mode {
                        let (title, initial) = match target {
                            console::osk::OskTarget::ModSearch => {
                                ("Search mods", mods.read(cx).current_query(cx))
                            }
                            console::osk::OskTarget::ModProfileName => {
                                ("Profile name", mods.read(cx).current_profile_name(cx))
                            }
                            console::osk::OskTarget::LibrarySearch => {
                                ("Search library", self.query.clone())
                            }
                            console::osk::OskTarget::WifiPassword { .. } => {
                                ("Wi-Fi password", String::new())
                            }
                        };
                        self.open_osk(title, target, &initial, cx);
                    } else if target == console::osk::OskTarget::ModSearch {
                        mods.update(cx, |m, cx| m.focus_search(window, cx));
                    }
                }
            }
            return;
        }
        if let Some(details) = self.details.clone() {
            match details.update(cx, |page, cx| page.on_pad(pad, window, cx)) {
                details::DetailsPadOutcome::Handled => {}
                details::DetailsPadOutcome::Close => {
                    self.details = None;
                    cx.notify();
                }
                details::DetailsPadOutcome::OpenMods(key) => {
                    self.open_mods(&key, window, cx);
                }
                details::DetailsPadOutcome::OpenMenu(key, origin) => {
                    self.open_game_menu(key, origin, cx);
                    self.desktop_pad.enter_game_menu();
                }
                details::DetailsPadOutcome::Action(key, kind) => match kind {
                    "download" => {
                        if !self.primary_download_action(&key, cx) {
                            self.action(key, "install", cx);
                        }
                    }
                    other => {
                        self.run_game_menu_action(key, other, window, cx);
                        if self.confirm.is_some() {
                            self.desktop_pad.enter_confirm();
                        }
                    }
                },
            }
            return;
        }
        self.on_desktop_pad(pad, window, cx);
    }

    fn reset_rows(&mut self) {
        self.card_tilt.clear();
        self.wheel.reset(0.);
        self.wheel_needs_sync = false;
        let show_skeletons = (self.starting && self.games.is_empty())
            || (self.in_store_mode() && self.store_loading && self.store_games.is_empty());
        if self.view_mode == library::LibraryViewMode::List && !self.in_store_mode() && !show_skeletons
        {
            let count = if self.visible.is_empty() {
                1
            } else {
                2 + self.visible.len()
            };
            self.rows.reset_with_uniform_height(count, px(self.zoom * 4.4));
            return;
        }
        self.rows.reset_with_uniform_height(
            1 + (if show_skeletons {
                24
            } else {
                self.visible.len()
            })
            .div_ceil(self.columns),
            px(self.row_height),
        );
    }

    fn scroll(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.is_some()
            || self.mods.is_some()
            || self.has_modal_open()
            || self.closing
        {
            return;
        }
        let position = -f32::from(self.rows.scroll_px_offset_for_scrollbar().y) as f64;
        self.card_tilt.clear();
        let ScrollDelta::Lines(lines) = event.delta else {
            self.wheel.reset(position);
            self.wheel_needs_sync = true;
            return;
        };
        if lines.y == 0. || event.modifiers.control {
            return;
        }
        cx.stop_propagation();
        if self.wheel_needs_sync {
            self.wheel.reset(position);
            self.wheel_needs_sync = false;
        }
        let max = f32::from(self.rows.max_offset_for_scrollbar().y) as f64;
        self.wheel.push(
            -lines.y as f64 * self.zoom as f64 * 2.5,
            Instant::now(),
            max,
        );
        self.schedule_scroll(window, cx);
    }

    fn schedule_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.wheel.active() || self.frame_pending {
            return;
        }
        self.frame_pending = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.frame_pending = false;
            if !this.wheel.active() {
                return;
            }
            let position = this.wheel.sample(Instant::now());
            let offset = -window.pixel_snap(px(position as f32));
            this.rows.set_offset_from_scrollbar(point(px(0.), offset));
            cx.notify();
            this.schedule_scroll(window, cx);
        });
    }

    fn notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text);
        self.notice_task = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(millis(6500)).await;
            this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// A notice for work in progress: it stays until the next notice replaces it.
    fn notice_until_replaced(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text);
        self.notice_task = None;
        cx.notify();
    }

    fn card(&mut self, i: usize, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let g = &self.active_games()[i];
        let store_listing = self
            .in_store_mode()
            .then(|| self.store_listings.get(&g.source.key))
            .flatten();
        let scope = self.library_scope();
        let installed = g.installed(scope, self.host);
        let installed_here = installed == 1;
        let playable = installed_here && g.source.launch.is_some();
        let modded = playable
            && (g.source.modded_launch || g.source.mods.as_ref().is_some_and(|m| m.launchable));
        let installable = scope != 2 && raesir_backend::actions::can_install(&g.source);
        let play_button = (scope != 2)
            .then(|| self.play_button(&g.source.key))
            .flatten();
        let unsupported = g.source.ferestre_unsupported_package;
        let action = if playable { "launch" } else { "install" };
        let progress = self.display_progress(&g.source.key);
        let working = progress
            .as_ref()
            .filter(|p| play_button.is_none() && !unsupported && downloads::has_primary_action(p));
        let can_uninstall = installed_here
            && g.source.uninstall.is_some()
            && !progress.as_ref().is_some_and(|p| p.active())
            && play_button.is_none();
        let error = progress.as_ref().and_then(|p| p.error);
        let action_tip = play_button
            .map(|state| state.tooltip().into())
            .or_else(|| {
                error
                    .filter(|e| *e != raesir_backend::steam_control::Error::XboxSignInRequired)
                    .map(|e| e.message().to_owned())
            })
            .or_else(|| {
                if let Some(progress) = working {
                    Some(downloads::button_tip(progress))
                } else if installable {
                    Some(
                        g.source
                            .install
                            .as_ref()
                            .and_then(|a| a.note.clone())
                            .unwrap_or_else(|| "Install".into()),
                    )
                } else if playable {
                    Some("Play".into())
                } else {
                    None
                }
            });
        let duplicate_systems = g.duplicate_systems(self.host);
        let show_compat = self.show_linux_compatibility();
        let compatibility_icon = self.compatibility.card_badge(g, show_compat);
        let key = g.key.clone();
        let uninstall_key = key.clone();
        let modded_key = key.clone();
        let menu_key = key.clone();
        let details_key = key.clone();
        let has_primary = playable || installable || working.is_some() || play_button.is_some();
        let show_modded = modded && working.is_none() && play_button.is_none();
        enum StoreCardAction {
            SteamFreeInstall {
                offer_key: String,
                appid: u32,
                title: String,
                tip: String,
            },
            EpicV2Checkout {
                offer_key: String,
                namespace: String,
                offer_id: String,
                title: String,
                tip: String,
            },
            OpenUrl {
                url: String,
                tip: String,
            },
        }
        let store_card_action = (!has_primary)
            .then(|| {
                let listing = store_listing?;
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
                    return Some(StoreCardAction::SteamFreeInstall {
                        offer_key: offer.game.key.clone(),
                        appid,
                        title: offer.game.title.clone(),
                        tip: "Install free on Steam".into(),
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
                    let tip = match &offer.price {
                        Some(price) if price.is_free => "Get free on Epic Games v2".into(),
                        Some(price) => format!("Buy on Epic Games v2 · {}", price.formatted),
                        None => "Get on Epic Games v2".into(),
                    };
                    return Some(StoreCardAction::EpicV2Checkout {
                        offer_key: offer.game.key.clone(),
                        namespace,
                        offer_id: offer.game.id.clone(),
                        title: offer.game.title.clone(),
                        tip,
                    });
                }
                let url = listing.offers.iter().find_map(|offer| {
                    match offer.game.store_page.as_ref().map(|a| &a.target) {
                        Some(raesir_backend::model::ActionTarget::Url { url }) => {
                            Some(url.clone())
                        }
                        _ => None,
                    }
                })?;
                let tip = listing
                    .offers
                    .first()
                    .map(|offer| {
                        let store_name =
                            raesir_backend::store_search::store_display_name(&offer.game.store);
                        if offer.owned_on_store {
                            format!("Owned on {store_name}")
                        } else if let Some(price) = &offer.price {
                            if price.is_free {
                                format!("Get free on {store_name}")
                            } else {
                                format!("View on {store_name} · {}", price.formatted)
                            }
                        } else {
                            format!("View on {store_name}")
                        }
                    })
                    .unwrap_or_else(|| "Open store page".into());
                Some(StoreCardAction::OpenUrl { url, tip })
            })
            .flatten();
        let store_rows = store_listing.map(|listing| {
            listing
                .offers
                .iter()
                .map(|offer| {
                    let store_icon = STORES
                        .iter()
                        .copied()
                        .find(|s| *s == offer.game.store)
                        .unwrap_or(STORES[g.store]);
                    let compat = self
                        .compatibility
                        .status(&offer.game, &offer.game.title, show_compat)
                        .and_then(|status| Some((status.badge?, status.label)));
                    let discount = offer
                        .price
                        .as_ref()
                        .and_then(|p| p.discount_percent)
                        .map(|pct| format!("-{pct}%"));
                    let price_text = if offer.owned_on_store {
                        Some("Owned".into())
                    } else {
                        offer.price.as_ref().map(|p| p.formatted.clone())
                    };
                    let tip = format!(
                        "{}\n{}",
                        offer.eligibility.headline, offer.eligibility.detail
                    );
                    (store_icon, compat, discount, price_text, offer.owned_on_store, tip)
                })
                .collect::<Vec<_>>()
        });
        let dimmed = if let Some(listing) = store_listing {
            !listing.offers.is_empty()
                && listing.offers.iter().all(|offer| {
                    matches!(
                        offer.eligibility.verdict,
                        raesir_backend::store_search::EligibilityVerdict::Incompatible
                            | raesir_backend::store_search::EligibilityVerdict::Unavailable
                    )
                })
        } else {
            !installed_here
        };
        let wishlisted = store_listing.is_some_and(|l| l.is_wishlisted());
        let pg_card = (!self.in_store_mode())
            .then(|| self.personal_games.get(g.source.key.as_str()))
            .flatten();
        let is_fav = pg_card.is_some_and(|p| p.favourite);
        let alt_store_icons: Vec<&'static str> = if store_listing.is_none() {
            self.duplicate_alts
                .get(&i)
                .map(|alts| {
                    alts.iter()
                        .filter_map(|&idx| self.games.get(idx).map(|alt| STORES[alt.store]))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let compact_store_card = self.console_mode || width < self.zoom * 14.5;
        let badges = div()
            .absolute()
            .inset_0()
            .when(wishlisted, |d| {
                let overlap = width * CARD_POSTER_RATIO * CARD_TITLE_OVERLAP;
                let extra_bottom = if compact_store_card && store_rows.is_some() {
                    self.zoom * 2.4
                } else {
                    0.
                };
                d.child(
                    div()
                        .absolute()
                        .bottom(px(self.zoom * 0.55 + overlap + extra_bottom))
                        .left(rems(0.5))
                        .px(rems(0.55))
                        .py(rems(0.15))
                        .rounded_full()
                        .bg(rgba(0xe11d48dd))
                        .text_color(rgb(0xfff1f2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("♥ Wishlist"),
                )
            })
            .when_some(store_rows, |d, rows| {
                if compact_store_card {
                    let first_compat = rows.iter().find_map(|(_, c, _, _, _, _)| c.clone());
                    let primary_price = rows
                        .iter()
                        .find(|(_, _, d, p, owned, _)| !*owned && (d.is_some() || p.is_some()))
                        .or_else(|| {
                            rows.iter()
                                .find(|(_, _, d, p, _, _)| d.is_some() || p.is_some())
                        })
                        .map(|(_, _, disc, price, owned, tip)| {
                            (disc.clone(), price.clone(), *owned, tip.clone())
                        });
                    return d
                        .child(
                            div()
                                .absolute()
                                .top(rems(0.5))
                                .left(rems(0.5))
                                .flex()
                                .items_center()
                                .gap(rems(0.3))
                                .children(rows.iter().take(2).map(|(store_icon, _, _, _, _, _)| {
                                    div()
                                        .size(rems(1.9))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(rgba(0x101010b3))
                                        .child(icon(store_icon))
                                }))
                                .when_some(first_compat, |d, (badge, reason)| {
                                    d.child(
                                        div()
                                            .id(("store-row-compat", i * 16))
                                            .size(rems(1.9))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(rgba(0x101010b3))
                                            .child(badge.icon().size(rems(1.4)))
                                            .tooltip(move |_, cx| {
                                                cx.new(|_| crate::header::Tooltip(reason.into()))
                                                    .into()
                                            }),
                                    )
                                }),
                        )
                        .when_some(primary_price, |d, (discount, price_text, owned, tip)| {
                            d.child(
                                div()
                                    .id(("store-row-price", i * 16))
                                    .absolute()
                                    .bottom(rems(0.5))
                                    .left(rems(0.5))
                                    .h(rems(2.05))
                                    .px(rems(0.55))
                                    .gap(rems(0.3))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .whitespace_nowrap()
                                    .bg(rgba(0x101010d9))
                                    .text_size(rems(CARD_TITLE_FONT_SIZE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when_some(discount, |d, pct| {
                                        d.child(div().text_color(rgb(0x9ff4bc)).child(pct))
                                    })
                                    .when_some(price_text, |d, text| {
                                        d.child(
                                            div()
                                                .text_color(if owned {
                                                    rgb(0x9ff4bc)
                                                } else {
                                                    rgb(0xf0f8f3)
                                                })
                                                .child(text),
                                        )
                                    })
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| crate::header::Tooltip(tip.clone())).into()
                                    }),
                            )
                        });
                }
                d.child(
                    div()
                        .absolute()
                        .top(rems(0.5))
                        .left(rems(0.5))
                        .right(rems(0.5))
                        .flex()
                        .flex_col()
                        .gap(rems(0.35))
                        .children(rows.into_iter().enumerate().map(
                            |(row_idx, (store_icon, compat, discount, price_text, owned, tip))| {
                                div()
                                    .flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.35))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.3))
                                            .child(
                                                div()
                                                    .size(rems(1.9))
                                                    .rounded_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .bg(rgba(0x101010b3))
                                                    .child(icon(store_icon)),
                                            )
                                            .when_some(compat, |d, (badge, reason)| {
                                                d.child(
                                                    div()
                                                        .id((
                                                            "store-row-compat",
                                                            i * 16 + row_idx,
                                                        ))
                                                        .size(rems(1.9))
                                                        .rounded_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .bg(rgba(0x101010b3))
                                                        .child(badge.icon().size(rems(1.4)))
                                                        .tooltip(move |_, cx| {
                                                            cx.new(|_| {
                                                                crate::header::Tooltip(
                                                                    reason.into(),
                                                                )
                                                            })
                                                            .into()
                                                        }),
                                                )
                                            }),
                                    )
                                    .when(discount.is_some() || price_text.is_some(), |d| {
                                        d.child(
                                            div()
                                                .id(("store-row-price", i * 16 + row_idx))
                                                .h(rems(2.15))
                                                .px(rems(0.65))
                                                .gap(rems(0.35))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(rgba(0x101010cc))
                                                .text_size(rems(CARD_TITLE_FONT_SIZE))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .when_some(discount, |d, pct| {
                                                    d.child(div().text_color(rgb(0x9ff4bc)).child(pct))
                                                })
                                                .when_some(price_text, |d, text| {
                                                    d.child(
                                                        div()
                                                            .text_color(if owned {
                                                                rgb(0x9ff4bc)
                                                            } else {
                                                                rgb(0xf0f8f3)
                                                            })
                                                            .child(text),
                                                    )
                                                })
                                                .tooltip(move |_, cx| {
                                                    cx.new(|_| crate::header::Tooltip(tip.clone()))
                                                        .into()
                                                }),
                                        )
                                    })
                            },
                        )),
                )
            })
            .when(store_listing.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(rems(0.5))
                        .left(rems(0.5))
                        .flex()
                        .items_center()
                        .gap(rems(0.3))
                        .child(
                            div()
                                .size(rems(1.9))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x101010b3))
                                .child(icon(STORES[g.store])),
                        )
                        .children(alt_store_icons.into_iter().take(2).map(|st_icon| {
                            div()
                                .size(rems(1.9))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x101010b3))
                                .child(icon(st_icon))
                        }))
                        .when(is_fav, |d| {
                            d.child(
                                div()
                                    .size(rems(1.9))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x101010b3))
                                    .child(icon("star").size(rems(1.2)).text_color(rgb(0xf6d48b))),
                            )
                        })
                        .when_some(compatibility_icon, |d, (badge, reason)| {
                            d.child(
                                div()
                                    .id(("linux-compatibility", i))
                                    .size(rems(1.9))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x101010b3))
                                    .child(badge.icon().size(rems(1.4)))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| crate::header::Tooltip(reason.into())).into()
                                    }),
                            )
                        }),
                )
            })
            .when(g.source.game_pass, |d| {
                let overlap = width * CARD_POSTER_RATIO * CARD_TITLE_OVERLAP;
                d.child(
                    div()
                        .id(("game-pass-badge", i))
                        .absolute()
                        .bottom(px(self.zoom * 0.55 + overlap))
                        .left(rems(0.5))
                        .size(rems(1.9))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x101010b3))
                        .child(icon("game-pass"))
                        .tooltip(|_, cx| {
                            cx.new(|_| crate::header::Tooltip("Game Pass".into())).into()
                        }),
                )
            })
            .when(!duplicate_systems.is_empty() && store_listing.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(rems(0.5))
                        .right(rems(0.5))
                        .h(rems(1.9))
                        .px(rems(0.5))
                        .gap(rems(0.4))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(0xbc303d))
                        .child(icon("warning").size(rems(1.1)).text_color(rgb(0xffffff)))
                        .children(duplicate_systems.into_iter().map(|os| {
                            system_icon(if os == Os::Linux { "linux" } else { "windows" })
                                .size(rems(1.3))
                        })),
                )
            })
            .when_some(
                (installed == 2)
                    .then(|| g.foreign_install_badge(self.host))
                    .flatten(),
                |d, os| {
                    let (icon, hint) = if os == Os::Linux {
                        ("linux", "Installed on Linux")
                    } else {
                        ("windows", "Installed on Windows")
                    };
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id(("foreign-install", i))
                                    .flex()
                                    .child(system_icon(icon).size(rems(1.8)))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| crate::header::Tooltip(hint.into())).into()
                                    }),
                            ),
                    )
                },
            );
        let pad_focused = self
            .desktop_pad
            .focused_grid()
            .and_then(|pos| self.visible.get(pos).copied())
            == Some(i);
        let show_card_actions = if self.console_mode {
            play_button.is_some() || working.is_some()
        } else {
            can_uninstall || show_modded || has_primary || store_card_action.is_some()
        };
        let actions = show_card_actions.then(|| {
                div()
                    .when(can_uninstall && !self.console_mode, |d| {
                        d.child(
                            action_button(("uninstall", i), "trash", "Uninstall")
                                .size(rems(header::BUTTON_WIDTH))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.action(uninstall_key.to_string(), "uninstall", cx);
                                })),
                        )
                    })
                    .when(show_modded && !self.console_mode, |d| {
                        d.child(
                            game_action_button(
                                ("launch-modded", i),
                                None,
                                None,
                                "mods",
                                None,
                                Some("Launch modded".into()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.action(modded_key.to_string(), "launch-modded", cx);
                            })),
                        )
                    })
                    .when(has_primary, |d| {
                        d.child(
                            game_action_button(
                                (play_button.map_or("action", PlayButton::element_id), i),
                                play_button,
                                working,
                                if playable { "play" } else { "install" },
                                None,
                                action_tip,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                match play_button {
                                    Some(button) if button.can_quit() => {
                                        this.action(key.to_string(), "quit", cx)
                                    }
                                    None if !this.primary_download_action(&key, cx) => {
                                        this.action(key.to_string(), action, cx);
                                    }
                                    _ => {}
                                }
                            })),
                        )
                    })
                    .when_some(
                        (!self.console_mode).then_some(store_card_action).flatten(),
                        |d, card_action| match card_action {
                        StoreCardAction::SteamFreeInstall {
                            offer_key,
                            appid,
                            title,
                            tip,
                        } => d.child(
                            game_action_button(
                                ("store-install", i),
                                None,
                                None,
                                "install",
                                None,
                                Some(tip),
                            )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.claim_steam_free(
                                        offer_key.clone(),
                                        appid,
                                        true,
                                        title.clone(),
                                        cx,
                                    );
                                })),
                        ),
                        StoreCardAction::EpicV2Checkout {
                            offer_key,
                            namespace,
                            offer_id,
                            title,
                            tip,
                        } => d.child(
                            header::button_tooltip(
                                header::item_action(("store-buy", i), false)
                                    .size(rems(header::BUTTON_WIDTH))
                                    .child(icon("store").text_color(rgb(0xf0f0f0))),
                                tip,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.checkout_epic_v2(
                                    offer_key.clone(),
                                    namespace.clone(),
                                    offer_id.clone(),
                                    title.clone(),
                                    cx,
                                );
                            })),
                        ),
                        StoreCardAction::OpenUrl { url, tip } => d.child(
                            header::button_tooltip(
                                header::item_action(("store-buy", i), false)
                                    .size(rems(header::BUTTON_WIDTH))
                                    .child(icon("store").text_color(rgb(0xf0f0f0))),
                                tip,
                            )
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                                    cx.open_url(&url);
                                }
                            }),
                        ),
                    })
            });
        let title = g.title.clone();
        let cover = g.card_poster.clone();
        let tilt_id = i as u64;
        let tilt = self.card_tilt.sample(tilt_id);
        let warped = match cover.as_deref() {
            Some(poster) => self.card_tilt.warped_cover(
                tilt_id,
                poster,
                width,
                width * CARD_POSTER_RATIO,
                self.zoom * 0.8,
                dimmed,
            ),
            None => self.card_tilt.warped_surface(
                tilt_id,
                width,
                width * CARD_POSTER_RATIO,
                self.zoom * 0.8,
                0x181818,
            ),
        };
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let move_bounds = bounds.clone();
        views::ArtworkCard {
            width,
            ratio: CARD_POSTER_RATIO,
            title,
            cover,
            dimmed,
            show_title: false,
            tilt,
            warped,
        }
        .render(("poster", i), Some(badges), actions, self.zoom)
        .id(("card", i))
        .when(pad_focused, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(rems(width / self.zoom * 0.2))
                    .right(rems(width / self.zoom * 0.2))
                    .h(px(3.5))
                    .rounded_full()
                    .bg(rgb(theme::ACCENT))
                    .shadow(theme::accent_glow(10.)),
            )
        })
        .on_prepaint(move |paint, _, _| bounds.set(paint.bounds))
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
            let rect = move_bounds.get();
            let w = f32::from(rect.size.width);
            let h = f32::from(rect.size.height);
            if w > 0. && h > 0. {
                let nx = ((f32::from(event.position.x - rect.origin.x) / w) * 2. - 1.).clamp(-1., 1.);
                let ny = ((f32::from(event.position.y - rect.origin.y) / h) * 2. - 1.).clamp(-1., 1.);
                this.card_tilt
                    .hover_at(tilt_id, nx, ny, window, cx, |this| &mut this.card_tilt);
            }
        }))
        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
            if !*hovered {
                this.card_tilt
                    .leave(tilt_id, window, cx, |this| &mut this.card_tilt);
            }
        }))
        .on_click(cx.listener(move |this, _, window, cx| {
            window.focus(&this.focus, cx);
            this.open_details(&details_key, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.open_game_menu(menu_key.to_string(), event.position, cx);
            }),
        )
    }
}

#[cfg(windows)]
fn hide_windows_border(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
    };

    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        let color = DWMWA_COLOR_NONE;
        // Windows 11 accepts this attribute. Older versions retain their
        // system outline and native resize hit testing still works.
        unsafe {
            DwmSetWindowAttribute(
                handle.hwnd.get() as _,
                DWMWA_BORDER_COLOR as u32,
                (&raw const color).cast(),
                size_of::<u32>() as u32,
            );
        }
    }
}

#[cfg(target_os = "linux")]
fn x11_window_id(window: &Window) -> Option<u32> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn hide_x11_frame(window: &Window) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::{protocol::xproto::*, wrapper::ConnectionExt as _};

    if matches!(window.window_decorations(), Decorations::Server)
        && let Some(id) = x11_window_id(window)
    {
        // GPUI requests a server frame if X11 compositing is unavailable.
        // An opaque client window can still ask the window manager to remove it.
        let (connection, _) = x11rb::connect(None)?;
        let hints = connection.intern_atom(false, b"_MOTIF_WM_HINTS")?.reply()?.atom;
        const HINT_DECORATIONS: u32 = 1 << 1;
        connection
            .change_property32(PropMode::REPLACE, id, hints, hints, &[HINT_DECORATIONS, 0, 0, 0, 0])?
            .check()?;
    }
    Ok(())
}

fn client_titlebar(window: &Window) -> bool {
    #[cfg(target_os = "linux")]
    if x11_window_id(window).is_some() {
        return true;
    }
    cfg!(windows) || matches!(window.window_decorations(), Decorations::Client { .. })
}

#[cfg(target_os = "linux")]
fn resize_border(window: &Window) -> Div {
    let mut border = div().absolute().inset_0();
    if client_titlebar(window) && !window.is_maximized() && !window.is_fullscreen() {
        let tiling = match window.window_decorations() {
            Decorations::Client { tiling } => tiling,
            Decorations::Server => Tiling::default(),
        };
        let grip = px(5.);
        let handle = |edge: ResizeEdge| {
            div().absolute().cursor(edge.into()).on_mouse_down(
                MouseButton::Left,
                move |_, window, _| {
                    window.start_window_resize(edge);
                },
            )
        };
        border = border
            .when(!tiling.top, |d| {
                d.child(handle(ResizeEdge::Top).top_0().w_full().h(grip))
            })
            .when(!tiling.bottom, |d| {
                d.child(handle(ResizeEdge::Bottom).bottom_0().w_full().h(grip))
            })
            .when(!tiling.left, |d| {
                d.child(handle(ResizeEdge::Left).left_0().h_full().w(grip))
            })
            .when(!tiling.right, |d| {
                d.child(handle(ResizeEdge::Right).right_0().h_full().w(grip))
            })
            .when(!tiling.top && !tiling.left, |d| {
                d.child(handle(ResizeEdge::TopLeft).top_0().left_0().size(grip))
            })
            .when(!tiling.top && !tiling.right, |d| {
                d.child(handle(ResizeEdge::TopRight).top_0().right_0().size(grip))
            })
            .when(!tiling.bottom && !tiling.left, |d| {
                d.child(
                    handle(ResizeEdge::BottomLeft)
                        .bottom_0()
                        .left_0()
                        .size(grip),
                )
            })
            .when(!tiling.bottom && !tiling.right, |d| {
                d.child(
                    handle(ResizeEdge::BottomRight)
                        .bottom_0()
                        .right_0()
                        .size(grip),
                )
            });
    }
    border
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_active_social_chat(window.is_window_active());
        compatibility::request_details(self, cx);
        if !self.downloads_open {
            self.downloads_visible.clear();
        }
        let viewport = f32::from(window.viewport_size().width);
        self.viewport_height = f32::from(window.viewport_size().height);
        let search_focused = self.search.focus_handle(cx).is_focused(window);
        if !search_focused && self.osk.is_none() && self.pad_search_open {
            self.pad_search_open = false;
        }
        let show_controls_pill = (self.console_mode || self.desktop_pad.visible)
            && !self.pad_search_open
            && !search_focused;
        let header_state = HeaderState {
            store: self.store,
            visible_stores: self.backend.visible_stores(),
            status: self.status,
            os: self.os,
            access: self.access,
            verification: self.verification,
            show_verification: self.show_linux_compatibility(),
            show_drives: self.show_drive_filter(),
            sort: self.library_sort,
            view_mode: self.view_mode,
            personal: self.personal_filters.clone(),
            query: self.query.clone(),
            menu: self.menu,
            filters_open: self.filters_open,
            stats_open: self.stats_modal.is_some(),
            tierlist_open: self.tierlist.is_some(),
            what_to_play_open: self.what_to_play.is_some(),
            friends_open: self.friends_panel.open,
            friends_online: self.social.connected.then(|| self.social.online_count()),
            friends_attention: self.social.unread_total() + self.social.invites.len() as u32,
            syncing: self.syncing,
            downloads: self.download_summary(),
            downloads_open: self.downloads_open,
            add_modal_open: self.sideload_modal.is_some(),
            focused: self.active_header_target(),
            controls_pill: show_controls_pill.then_some(self.gamepad_family),
            console_mode: self.console_mode,
            system_status: self.deck.system_status.clone(),
            gamepad_family: self.gamepad_family,
            zoom: self.zoom,
            viewport,
        };
        if self.header_state != header_state {
            if self.header_state.bottom() != header_state.bottom() {
                self.rows.remeasure_items(0..1);
            }
            self.header_state = header_state.clone();
            self.header.update(cx, |header, cx| {
                header.state = header_state;
                cx.notify();
            });
        }
        let (card_target_w, min_cols) = if self.console_mode {
            (11.5, 4)
        } else {
            (16.5, 2)
        };
        let views::CardGrid {
            columns,
            width,
            row_height,
        } = views::CardGrid::new(
            viewport,
            self.zoom,
            card_target_w,
            min_cols,
            CARD_POSTER_RATIO,
            false,
        );
        if self.details.is_none()
            && (columns != self.columns || (row_height - self.row_height).abs() > 0.01)
        {
            self.columns = columns;
            self.row_height = row_height;
            self.reset_rows();
        }
        #[cfg(target_os = "linux")]
        let border = resize_border(window);
        artwork::maintain(self, window, cx);
        if self.details.is_some()
            || self.mods.is_some()
            || self.menu
            || self.providers_open
            || self.eac_modal.is_some()
            || self.stats_modal.is_some()
            || self.game_settings.is_some()
            || self.proton_modal.is_some()
            || self.mangohud_modal.is_some()
            || self.game_settings_modal.is_some()
            || self.diagnostic_log_open
            || self.replay_modal_open
            || self.overlay_modal_open
            || self.friends_panel.open
            || self.replay_game_settings.is_some()
            || self.sideload_modal.is_some()
            || self.saves_modal.is_some()
            || self.sync_modal.is_some()
            || self.lan_share_modal.is_some()
            || !self.lan_share_pending.is_empty()
            || self.storage_modal.is_some()
            || self.tierlist.is_some()
            || self.downloads_open
            || self.game_menu.is_some()
            || self.confirm.is_some()
        {
            self.card_tilt.clear();
        } else if let Some(&game_idx) = self
            .desktop_pad
            .focused_grid()
            .and_then(|pos| self.visible.get(pos))
            && self.card_tilt.sample(game_idx as u64).is_none()
        {
            self.card_tilt
                .hover_at(game_idx as u64, 0., -0.2, window, cx, |this| {
                    &mut this.card_tilt
                });
        }
        self.card_tilt.release_textures(window);
        let this = cx.weak_entity();
        let rows = list(self.rows.clone(), move |row, _, cx| {
            this.update(cx, |this, cx| {
                if row == 0 {
                    return this.banners(cx).into_any_element();
                }
                if this.view_mode == library::LibraryViewMode::List
                    && !this.in_store_mode()
                    && !(this.starting && this.games.is_empty())
                {
                    if row == 1 {
                        return div()
                            .w_full()
                            .px(rems(1.5))
                            .pb(rems(0.4))
                            .child(this.list_header(cx))
                            .into_any_element();
                    }
                    let Some(&idx) = this.visible.get(row - 2) else {
                        return div().into_any_element();
                    };
                    compatibility::request(this, idx, cx);
                    artwork::request(this, idx, cx);
                    return div()
                        .w_full()
                        .px(rems(1.5))
                        .child(this.render_list_row(idx, cx))
                        .into_any_element();
                }
                let indices: Vec<_> = this
                    .visible
                    .iter()
                    .skip((row - 1) * columns)
                    .take(columns)
                    .copied()
                    .collect();
                for &i in &indices {
                    if this.in_store_mode() {
                        let offers: Vec<_> = this
                            .store_games
                            .get(i)
                            .and_then(|g| this.store_listings.get(&g.source.key))
                            .map(|listing| {
                                listing
                                    .offers
                                    .iter()
                                    .map(|o| (o.game.clone(), o.game.title.clone()))
                                    .collect()
                            })
                            .unwrap_or_default();
                        for (game, title) in offers {
                            compatibility::request_game(this, &game, &title, cx);
                        }
                    } else {
                        compatibility::request(this, i, cx);
                    }
                    artwork::request(this, i, cx);
                }
                div()
                    .flex()
                    .w_full()
                    .h(px(row_height))
                    .gap(rems(1.25))
                    .px(rems(1.5))
                    .pb(rems(1.15))
                    .when(
                        (this.starting && this.games.is_empty())
                            || (this.in_store_mode()
                                && this.store_loading
                                && this.store_games.is_empty()),
                        |d| {
                            d.children(
                                (0..columns)
                                    .map(|_| {
                                        views::ArtworkCard::skeleton(width, CARD_POSTER_RATIO, false)
                                    }),
                            )
                        },
                    )
                    .children(indices.into_iter().map(|i| this.card(i, width, cx)))
                    .into_any_element()
            })
            .unwrap_or_else(|_| div().into_any_element())
        })
        .size_full();
        if self.console_mode && self.details.is_none() {
            self.request_console_focused_hero(cx);
        }
        let deck_hero_bg = (self.console_mode && self.details.is_none())
            .then(|| self.render_deck_hero_backdrop());
        let checking_verification =
            self.active_verification().is_some() && self.compatibility.checking();
        let deck_menu_view = (self.console_mode && self.deck.menu_open)
            .then(|| self.render_deck_menu(cx));
        let deck_qam_view = (self.console_mode && self.deck.qam_open)
            .then(|| self.render_deck_qam(cx));
        let this = cx.weak_entity();
        let scroll_input = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && bounds.contains(&event.position) {
                        this.update(cx, |this, cx| this.scroll(event, window, cx))
                            .ok();
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        div()
            .id("root")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(if self.console_mode {
                rgb(0x07080a)
            } else {
                rgb(0x000000)
            })
            .when_some(deck_hero_bg, |d, bg| d.child(bg))
            .font_family(if cfg!(windows) {
                "Segoe UI"
            } else {
                "Adwaita Sans"
            })
            .text_size(rems(1.125))
            .text_color(rgb(0xf0f8f3))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClearSearch, window, cx| {
                if this.osk.is_some() {
                    this.apply_osk_action(console::osk::OskAction::Cancel, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.pad_search_open {
                    this.close_pad_search(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.filters_open {
                    this.filters_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.quick_launch.is_some() {
                    this.close_quick_launch(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.what_to_play.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.tierlist.is_some() {
                    this.dismiss_tierlist_escape(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.confirm.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.replay_game_settings.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.diagnostic_log_open {
                    this.diagnostic_log_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.game_settings_modal.is_some() {
                    this.save_and_close_launch_settings(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.mangohud_modal.is_some() {
                    this.close_mangohud_settings(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.proton_modal.is_some() {
                    this.close_proton_manager(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.friends_panel.open {
                    this.friends_panel.open = false;
                    this.friends_panel.status_menu_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.overlay_modal_open {
                    this.overlay_modal_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.replay_modal_open {
                    this.replay_modal_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.sideload_modal.is_some() {
                    this.close_sideload_modal(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.eac_modal.is_some() {
                    this.close_eac_setup(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.dismiss_statistics(cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.game_settings.is_some() {
                    this.close_game_settings(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.saves_modal.is_some() {
                    this.close_game_saves(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.sync_modal.is_some() {
                    this.close_sync_modal(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.lan_share_modal.is_some() {
                    this.close_lan_share_modal(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.storage_modal.is_some() {
                    this.close_storage_modal(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.providers_open {
                    this.close_providers(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.mods.is_some() && (this.menu || this.downloads_open) {
                    this.menu = false;
                    this.close_downloads(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.mods.as_ref().is_some_and(|page| {
                    page.update(cx, |page, cx| page.dismiss_overlay(window, cx))
                }) {
                    cx.stop_propagation();
                    return;
                }
                if this.mods.take().is_some() {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.game_menu.take().is_some() || this.dismiss_details(window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                this.search.update(cx, |search, cx| search.emplace("", cx));
                this.menu = false;
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                #[cfg(feature = "profile")]
                if key.key == "f12" {
                    eprintln!(
                        "Display refresh: {:?} Hz",
                        window
                            .refresh_interval(cx)
                            .map(|interval| 1. / interval.as_secs_f64())
                    );
                    window.cycle_debug_frame_overlay_mode();
                    return;
                }
                let overlay_cfg = this.backend.overlay_config();
                if overlay_cfg.enabled && Launcher::matches_hotkey(&overlay_cfg.toggle_hotkey, key) {
                    this.toggle_overlay_window(cx);
                    cx.stop_propagation();
                    return;
                }
                let replay_cfg = this.backend.replay_config();
                if Launcher::matches_hotkey(&replay_cfg.save_hotkey, key) {
                    this.trigger_save_replay(cx);
                    cx.stop_propagation();
                    return;
                }
                if let Some(osk) = this.osk.as_mut() {
                    if let Some(action) = osk.on_key(key) {
                        this.apply_osk_action(action, window, cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                if this.handle_quick_launch_key(key, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_tierlist_key(key, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if key.modifiers.control || key.modifiers.platform {
                    if key.key == "k" {
                        if this.filters_open {
                    this.filters_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.quick_launch.is_some() {
                            this.close_quick_launch(window, cx);
                        } else {
                            this.open_quick_launch(window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                }
                if key.modifiers.control {
                    if key.key == "f" {
                        if let Some(mods) = &this.mods {
                            mods.update(cx, |mods, cx| mods.focus_search(window, cx));
                            return;
                        }
                        this.details = None;
                        window.focus(&this.search.focus_handle(cx), cx);
                        return;
                    }
                    match key.key.as_str() {
                        "=" | "+" => this.zoom = (this.zoom + 1.).min(22.),
                        "-" => this.zoom = (this.zoom - 1.).max(12.),
                        "0" => this.zoom = 16.,
                        _ => return,
                    }
                    window.set_rem_size(px(this.zoom));
                    this.rows.remeasure_items(0..this.rows.item_count());
                    this.save_zoom(cx);
                    cx.notify();
                    return;
                }
                if is_search_shortcut_key(key) && this.focus_search_from_shortcut(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if key.key == "left"
                    && this
                        .stats_modal
                        .as_mut()
                        .is_some_and(|s| s.step_review_slide(-1))
                {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if key.key == "right"
                    && this
                        .stats_modal
                        .as_mut()
                        .is_some_and(|s| s.step_review_slide(1))
                {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.console_mode
                    && !this.search.focus_handle(cx).is_focused(window)
                    && let Some(pad) = gamepad::pad_from_key(key)
                {
                    if event.is_held && pad == gamepad::Pad::A {
                        if let Some(hold) = this.deck.play_hold.as_mut() {
                            hold.key_release_task = None;
                        }
                    } else {
                        this.dispatch_pad(pad, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                if key.key == "escape" {
                    if this.pad_search_open {
                        this.close_pad_search(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.replay_game_settings.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.friends_panel.open {
                        this.friends_panel.open = false;
                        this.friends_panel.status_menu_open = false;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.overlay_modal_open {
                        this.overlay_modal_open = false;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.replay_modal_open {
                        this.replay_modal_open = false;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.filters_open {
                    this.filters_open = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.quick_launch.is_some() {
                    this.close_quick_launch(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.what_to_play.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.tierlist.is_some() {
                    this.dismiss_tierlist_escape(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.confirm.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.diagnostic_log_open {
                        this.diagnostic_log_open = false;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.game_settings_modal.is_some() {
                        this.save_and_close_launch_settings(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.mangohud_modal.is_some() {
                        this.close_mangohud_settings(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.proton_modal.is_some() {
                        this.close_proton_manager(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.dismiss_statistics(cx) {
                        cx.stop_propagation();
                        return;
                    }
                    if this.game_settings.is_some() {
                        this.close_game_settings(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.sideload_modal.is_some() {
                        this.close_sideload_modal(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.saves_modal.is_some() {
                        this.close_game_saves(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.sync_modal.is_some() {
                        this.close_sync_modal(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.lan_share_modal.is_some() {
                        this.close_lan_share_modal(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.storage_modal.is_some() {
                        this.close_storage_modal(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.providers_open {
                        this.close_providers(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.mods.is_some() && (this.menu || this.downloads_open) {
                        this.menu = false;
                        this.close_downloads(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.mods.as_ref().is_some_and(|page| {
                        page.update(cx, |page, cx| page.dismiss_overlay(window, cx))
                    }) {
                        cx.stop_propagation();
                        return;
                    }
                    if this.mods.take().is_some() {
                        window.focus(&this.focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.downloads_open {
                        this.close_downloads(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.game_menu.take().is_some() || this.dismiss_details(window, cx) {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    this.search.update(cx, |search, cx| search.emplace("", cx));
                    this.menu = false;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                if this.console_mode
                    && !this.search.focus_handle(cx).is_focused(window)
                    && gamepad::pad_from_key(&event.keystroke) == Some(gamepad::Pad::A)
                {
                    this.defer_keyboard_play_hold_release(cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                if !this.console_mode && this.desktop_pad.visible {
                    this.desktop_pad.hide();
                    this.card_tilt.clear();
                    if let Some(details) = &this.details {
                        details.update(cx, |d, _| d.clear_pad_focus());
                    }
                    if let Some(mods) = &this.mods {
                        mods.update(cx, |m, _| m.clear_pad_focus());
                    }
                    cx.notify();
                }
            }))
            .when(self.details.is_none(), |d| {
                if self.console_mode {
                    let seq = self.deck.shelf_anim_seq;
                    let dir = self.deck.shelf_slide_dir;
                    d.child(scroll_input).child(
                        div()
                            .size_full()
                            .child(rows)
                            .with_animation(
                                ("deck-shelf-grid", seq),
                                Animation::new(millis(210)).with_easing(ease_out_quint()),
                                move |grid, p| {
                                    if dir == 0.0 {
                                        grid
                                    } else {
                                        grid.opacity(0.4 + 0.6 * p)
                                            .ml(rems(dir * (1.0 - p) * 3.5))
                                    }
                                },
                            ),
                    )
                } else {
                    d.child(scroll_input).child(rows)
                }
            })
            .when(
                self.details.is_none()
                    && !self.starting
                    && self.visible.is_empty()
                    && !(self.in_store_mode() && self.store_loading),
                |d| {
                    let xbox = self.store.is_some_and(|index| STORES[index] == "xbox");
                    let store_mode = self.in_store_mode();
                    let discounts_mode = self.in_discounts_mode();
                    let no_enabled_stores = store_mode && self.store_search_targets().is_empty();
                    let title = if checking_verification {
                        "Checking game compatibility…"
                    } else if no_enabled_stores {
                        "No platforms enabled"
                    } else if discounts_mode && self.store_error.is_some() {
                        "Could not load discounts"
                    } else if discounts_mode {
                        "No discounts found"
                    } else if store_mode && self.store_error.is_some() {
                        "Could not search stores"
                    } else if store_mode {
                        "No store results"
                    } else if self.load_error.is_some() {
                        "Could not load library"
                    } else if xbox && self.status == 1 {
                        "No installed Xbox games match these filters"
                    } else if self.games.is_empty() {
                        "No games found"
                    } else {
                        "No matching games"
                    };
                    let hint = if checking_verification {
                        None
                    } else if no_enabled_stores {
                        Some("Enable at least one platform in Settings → Providers.")
                    } else if store_mode && self.store_error.is_some() {
                        Some("Check your network connection or try a different search.")
                    } else if discounts_mode {
                        Some("Try a different search term or check back later.")
                    } else if store_mode {
                        Some("Try a different search term or enable more providers.")
                    } else if self.load_error.is_some() {
                        Some("Refresh to try again.")
                    } else if !self.games.is_empty() {
                        Some("Try a different filter or search.")
                    } else if !xbox {
                        Some("Refresh after signing in to a supported client.")
                    } else {
                        None
                    };
                    let indicator = checking_verification
                        .then(|| header::spinner("checking-verification", 2.));
                    d.child(
                        views::empty_state(title, hint, indicator)
                            .absolute()
                            .inset_0()
                            .top(rems(self.header_state.bottom())),
                    )
                },
            )
            .when(self.details.is_none() && self.mods.is_none(), |d| {
                d.child(self.header.clone())
            })
            .when(self.mods.is_none(), |d| {
                d.when_some(self.details.clone(), |d, page| d.child(page))
            })
            .when_some(self.mods.clone(), |d, mods| d.child(mods))
            .when_some(deck_menu_view, |d, menu| d.child(menu))
            .when_some(deck_qam_view, |d, qam| d.child(qam))
            .when(client_titlebar(window) && !window.is_fullscreen(), |d| {
                let drag_area = div().absolute().top_0().w_full().h(rems(0.6));
                #[cfg(windows)]
                let drag_area = drag_area.window_control_area(WindowControlArea::Drag);
                #[cfg(not(windows))]
                let drag_area = drag_area.on_mouse_down(MouseButton::Left, |event, window, _| {
                    if event.click_count == 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                });
                d.child(drag_area)
            })
            .map(|d| {
                #[cfg(target_os = "linux")]
                let d = d.child(border);
                d
            })
            .when(self.details.is_some() && self.mods.is_none(), |d| {
                d.when_some(self.diagnostic_banner_element(cx), |d, banner| {
                    d.child(
                        div()
                            .absolute()
                            .top(rems(4.2))
                            .left(rems(1.5))
                            .right(rems(1.5))
                            .child(banner),
                    )
                })
                .when_some(self.download_summary(), |d, label| {
                    d.child(
                        downloads::queue_pill(
                            label,
                            self.downloads_open,
                            self.downloads_bounds.clone(),
                        )
                        .absolute()
                        .top(rems(0.7))
                        .right(rems(if self.console_mode { 1.1 } else { 9.55 }))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_downloads(cx))),
                    )
                })
            })
            .when(self.menu, |d| d.child(self.settings(cx)))
            .when(self.providers_open, |d| d.child(self.providers_modal(cx)))
            .when(self.proton_modal.is_some(), |d| {
                d.child(self.proton_manager_modal(cx))
            })
            .when(self.mangohud_modal.is_some(), |d| {
                d.child(self.mangohud_modal_view(cx))
            })
            .when(self.game_settings_modal.is_some(), |d| {
                d.child(self.launch_settings_modal_view(cx))
            })
            .when(self.diagnostic_log_open, |d| {
                d.child(self.diagnostic_log_modal(cx))
            })
            .when(self.eac_modal.is_some(), |d| {
                d.child(self.eac_modal_view(cx))
            })
            .when(self.stats_modal.is_some(), |d| {
                d.child(self.statistics_modal(window, cx))
            })
            .when(self.replay_modal_open, |d| {
                d.child(self.replay_settings_modal(cx))
            })
            .when(self.overlay_modal_open, |d| {
                d.child(self.overlay_settings_modal(cx))
            })
            .when(self.replay_game_settings.is_some(), |d| {
                d.child(self.replay_game_settings_modal(cx))
            })
            .when(self.game_settings.is_some(), |d| {
                d.child(self.game_settings_modal(cx))
            })
            .when(self.sideload_modal.is_some(), |d| {
                d.child(self.sideload_modal_view(window, cx))
            })
            .when(self.saves_modal.is_some(), |d| {
                d.child(self.saves_modal_view(cx))
            })
            .when(self.sync_modal.is_some(), |d| {
                d.child(self.sync_modal_view(cx))
            })
            .when(self.lan_share_modal.is_some(), |d| {
                d.child(self.lan_share_modal_view(cx))
            })
            .when(!self.lan_share_pending.is_empty(), |d| {
                d.child(self.render_lan_share_approval_overlay(cx))
            })
            .when(self.storage_modal.is_some(), |d| {
                d.child(self.storage_modal_view(cx))
            })
            .when(self.filters_open && self.details.is_none(), |d| {
                d.child(self.filters_popover(cx))
            })
            .when(self.downloads_open, |d| d.child(self.download_popup(cx)))
            .when(self.friends_panel.open, |d| {
                d.child(self.render_friends_panel(window, cx))
            })
            .children(self.game_actions(cx))
            .when(self.confirm.is_some(), |d| {
                d.child(self.confirm_uninstall(cx))
            })
            .when(self.quick_launch.is_some(), |d| {
                d.child(self.quick_launch_modal(cx))
            })
            .when(self.what_to_play.is_some(), |d| {
                d.child(self.what_to_play_modal(cx))
            })
            .when(self.tierlist.is_some(), |d| {
                d.child(self.tierlist_modal(window, cx))
            })
            .when(
                self.details.is_none() && !self.selected_keys.is_empty(),
                |d| d.child(self.bulk_action_bar(cx)),
            )
            .when_some(self.osk.clone(), |d, osk| {
                let weak_press = cx.weak_entity();
                let weak_cancel = cx.weak_entity();
                d.child(console::osk::render_osk(
                    &osk,
                    self.gamepad_family,
                    move |r, c, window, cx| {
                        weak_press
                            .update(cx, |this, cx| {
                                if let Some(osk) = this.osk.as_mut() {
                                    let action = osk.activate_key(r, c);
                                    this.apply_osk_action(action, window, cx);
                                }
                            })
                            .ok();
                    },
                    move |window, cx| {
                        weak_cancel
                            .update(cx, |this, cx| {
                                this.apply_osk_action(console::osk::OskAction::Cancel, window, cx);
                            })
                            .ok();
                    },
                ))
            })
            .when(self.closing, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            pill()
                                .p(rems(2.))
                                .child("Closing clients and releasing mounts…"),
                        ),
                )
            })
            .when_some(self.notice.clone(), |d, text| {
                d.child(
                    div()
                        .absolute()
                        .bottom(rems(1.5))
                        .left(rems(1.))
                        .right(rems(1.))
                        .flex()
                        .justify_center()
                        .child(
                            pill()
                                .max_w(rems(40.))
                                .min_w_0()
                                .px(rems(1.25))
                                .py(rems(0.75))
                                .rounded(rems(1.2))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_normal()
                                        .text_center()
                                        .child(views::wrap_warning_paths(&text)),
                                ),
                        ),
                )
            })
    }
}

fn is_search_shortcut_key(key: &Keystroke) -> bool {
    !key.modifiers.control
        && !key.modifiers.alt
        && !key.modifiers.platform
        && !key.modifiers.function
        && (key.key_char.as_deref() == Some("/")
            || (key.key_char.is_none() && !key.modifiers.shift && key.key == "/"))
}

fn has_text_input_context(contexts: &[KeyContext]) -> bool {
    contexts
        .iter()
        .any(|context| context.contains(DEFAULT_INPUT_CONTEXT))
}

fn is_text_input_focused(window: &Window) -> bool {
    has_text_input_context(&window.context_stack())
}

#[derive(Debug, PartialEq, Eq)]
struct StartupOptions {
    launch_key: Option<String>,
    autostart: bool,
}

fn parse_startup_options(args: &[std::ffi::OsString]) -> StartupOptions {
    let mut launch_key = None;
    let mut autostart = false;
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].to_string_lossy();
        if arg == "--autostart" {
            autostart = true;
        } else if arg == "--launch" && i + 1 < args.len() {
            let value = args[i + 1].to_string_lossy().into_owned();
            if !value.is_empty() {
                launch_key = Some(value);
            }
            i += 1;
        } else if let Some(rest) = arg.strip_prefix("--launch=") {
            if !rest.is_empty() {
                launch_key = Some(rest.to_owned());
            }
        } else if let Some(key) = raesir_backend::shortcuts::parse_launch_uri(&arg) {
            launch_key = Some(key);
        }
        i += 1;
    }
    StartupOptions {
        launch_key,
        autostart,
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() == 3 && args[1] == "--download-worker" {
        raesir_backend::downloads::run_worker(std::path::Path::new(&args[2]));
        return;
    }
    if args.len() == 2 && matches!(args[1].to_str(), Some("--version" | "-V")) {
        println!("Raesir {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    #[cfg(feature = "benchmark")]
    if args.len() == 3 && args[1] == "--artwork-probe" {
        let cache_dir = std::env::var_os("RAESIR_CACHE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            raesir_backend::storage::application_dir(
                &dirs::cache_dir().expect("user cache directory"),
            )
        });
    let mod_uris: Vec<String> = args
        .iter()
        .skip(1)
        .filter_map(|arg| arg.to_str())
        .filter(|arg| raesir_backend::mods::uri_handler::is_mod_uri(arg))
        .map(str::to_owned)
        .collect();
    if !mod_uris.is_empty() {
        for uri in &mod_uris {
            let _ = raesir_backend::mods::uri_handler::enqueue_uri(&cache_dir, uri);
        }
        if raesir_backend::mods::uri_handler::running_instance_present(&cache_dir) {
            return;
        }
    }
    let _instance_lock = raesir_backend::mods::uri_handler::acquire_instance_lock(&cache_dir);
    let backend = backend::Backend::new();
        let mut game = raesir_backend::catalog::entry(
            "media",
            &args[2].to_string_lossy(),
            "Probe",
            vec![],
            "diagnostic",
        );
        game.cover = Some(args[2].to_string_lossy().into_owned());
        for stage in ["cold", "cached"] {
            let start = Instant::now();
            let ready = artwork::load(&backend, &game).expect("artwork probe");
            println!(
                "{stage}: {:.2} ms, {:?}",
                start.elapsed().as_secs_f64() * 1000.,
                ready.poster.as_ref().unwrap_or(&ready.card).size(0)
            );
        }
        return;
    }
    if args.len() == 6 && args[1] == "--steam-control" {
        let appid = args[4].to_string_lossy().parse().unwrap_or(0);
        raesir_backend::steam_control::helper(
            std::path::Path::new(&args[2]),
            appid,
            &args[3].to_string_lossy(),
            std::path::Path::new(&args[5]),
        );
        return;
    }
    if args.len() == 5 && args[1] == "--steam-mods" {
        raesir_backend::mods::steam_helper(
            std::path::Path::new(&args[2]),
            std::path::Path::new(&args[3]),
            std::path::Path::new(&args[4]),
        );
        return;
    }
    if args.len() == 5 && args[1] == "--steam-shader" {
        raesir_backend::steam_shader::helper(
            std::path::Path::new(&args[2]),
            std::path::Path::new(&args[3]),
            std::path::Path::new(&args[4]),
        );
        return;
    }
    if args.len() == 4 && args[1] == "--steam-library-probe" {
        raesir_backend::steam_ipc::helper(
            std::path::Path::new(&args[2]),
            std::path::Path::new(&args[3]),
        );
        return;
    }
    if args.len() == 4 && args[1] == "--steam-social" {
        raesir_backend::steam::social_ipc::helper(
            std::path::Path::new(&args[2]),
            std::path::Path::new(&args[3]),
        );
        return;
    }
    let startup = parse_startup_options(&args);
    let force_desktop = args.iter().any(|arg| arg == "--desktop")
        || std::env::var_os("RAESIR_DESKTOP").is_some();
    let start_console = !force_desktop
        && (args.iter().any(|arg| arg == "--console")
            || std::env::var_os("RAESIR_CONSOLE").is_some()
            || raesir_backend::emulation::is_steam_deck());
    let cache_dir = std::env::var_os("RAESIR_CACHE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            raesir_backend::storage::application_dir(
                &dirs::cache_dir().expect("user cache directory"),
            )
        });
    let mod_uris: Vec<String> = args
        .iter()
        .skip(1)
        .filter_map(|arg| arg.to_str())
        .filter(|arg| raesir_backend::mods::uri_handler::is_mod_uri(arg))
        .map(str::to_owned)
        .collect();
    if !mod_uris.is_empty() {
        for uri in &mod_uris {
            let _ = raesir_backend::mods::uri_handler::enqueue_uri(&cache_dir, uri);
        }
        if raesir_backend::mods::uri_handler::running_instance_present(&cache_dir) {
            return;
        }
    }
    let _instance_lock = raesir_backend::mods::uri_handler::acquire_instance_lock(&cache_dir);
    let backend = backend::Backend::new();

    raesir_backend::updater::sweep_stale_files(&backend.app_install_kind());
    #[cfg(windows)]
    if backend.is_default_data_dir()
        && let Ok(exe) = raesir_backend::shortcuts::own_exe()
    {
        let _ = raesir_backend::shortcuts::register_url_protocol(&exe);
    }
    if let Err(err) = backend.sync_autostart() {
        eprintln!("Could not sync autostart entry: {err}");
    }

    let (instance_tx, instance_rx) = futures::channel::mpsc::unbounded();
    let instance_guard = if std::env::var_os("RAESIR_ALLOW_MULTIPLE_INSTANCES").is_none() {
        let endpoint = raesir_backend::single_instance::endpoint_path(&backend.data);
        let msg = raesir_backend::single_instance::InstanceMessage {
            show: startup.launch_key.is_none(),
            launch_key: startup.launch_key.clone(),
        };
        match raesir_backend::single_instance::try_forward(&endpoint, &msg) {
            Ok(raesir_backend::single_instance::ForwardResult::Delivered) => return,
            Ok(raesir_backend::single_instance::ForwardResult::Unresponsive(reason)) => {
                eprintln!("Raesir is already running but did not respond: {reason}");
                return;
            }
            Ok(raesir_backend::single_instance::ForwardResult::NoInstance) | Err(_) => {
                raesir_backend::single_instance::listen(endpoint, move |incoming| {
                    let _ = instance_tx.unbounded_send(incoming);
                })
                .ok()
            }
        }
    } else {
        None
    };

    let app_backend = backend.clone();
    eprintln!(
        "Raesir: native GPUI; pill blur {}.",
        if std::env::var_os("RAESIR_NO_BLUR").is_some() {
            "disabled"
        } else {
            "enabled"
        }
    );
    gpui_platform::application()
        .with_assets(icons::assets())
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.bind_keys(default_bindings().as_keybindings(Some(DEFAULT_INPUT_CONTEXT)));
            cx.bind_keys([KeyBinding::new(
                "escape",
                ClearSearch,
                Some(DEFAULT_INPUT_CONTEXT),
            )]);
            let _shell = app_shell::AppShell::init(
                app_backend.clone(),
                instance_guard,
                instance_rx,
                startup.launch_key,
                startup.autostart,
                start_console,
                cx,
            );
        });
    if let Err(error) = backend.shutdown() {
        eprintln!("{error}");
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_INPUT_CONTEXT, has_text_input_context, is_search_shortcut_key};
    use gpui::{KeyContext, Keystroke, Modifiers};

    #[test]
    fn search_shortcut_matches_unmodified_and_layout_shifted_slash() {
        let plain = Keystroke {
            modifiers: Modifiers::none(),
            key: "/".into(),
            key_char: Some("/".into()),
        };
        assert!(is_search_shortcut_key(&plain));

        let synthetic = Keystroke::parse("/").expect("valid slash keystroke");
        assert!(is_search_shortcut_key(&synthetic));

        let shifted_layout = Keystroke {
            modifiers: Modifiers::shift(),
            key: "7".into(),
            key_char: Some("/".into()),
        };
        assert!(is_search_shortcut_key(&shifted_layout));

        let numpad = Keystroke {
            modifiers: Modifiers::none(),
            key: "divide".into(),
            key_char: Some("/".into()),
        };
        assert!(is_search_shortcut_key(&numpad));
    }

    #[test]
    fn search_shortcut_ignores_question_mark_and_modified_or_other_keys() {
        let question = Keystroke {
            modifiers: Modifiers::shift(),
            key: "?".into(),
            key_char: Some("?".into()),
        };
        assert!(!is_search_shortcut_key(&question));

        let shifted_without_char = Keystroke {
            modifiers: Modifiers::shift(),
            key: "/".into(),
            key_char: None,
        };
        assert!(!is_search_shortcut_key(&shifted_without_char));

        for modifiers in [
            Modifiers::control(),
            Modifiers::alt(),
            Modifiers::command(),
            Modifiers::function(),
        ] {
            let modified = Keystroke {
                modifiers,
                key: "/".into(),
                key_char: Some("/".into()),
            };
            assert!(!is_search_shortcut_key(&modified));
        }

        let letter = Keystroke {
            modifiers: Modifiers::none(),
            key: "f".into(),
            key_char: Some("f".into()),
        };
        assert!(!is_search_shortcut_key(&letter));
    }

    #[test]
    fn text_input_context_detection_matches_editable_text_stack() {
        let other = KeyContext::parse("Launcher").expect("valid context");
        let input = KeyContext::parse(DEFAULT_INPUT_CONTEXT).expect("valid input context");
        assert!(!has_text_input_context(&[]));
        assert!(!has_text_input_context(std::slice::from_ref(&other)));
        assert!(has_text_input_context(&[other, input]));
    }
}

#[cfg(test)]
mod cli_tests {
    use super::{StartupOptions, parse_startup_options};
    use std::ffi::OsString;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_launch_uri_cli_arg_and_autostart_flag() {
        assert_eq!(
            parse_startup_options(&args(&["raesir", "raesir://launch/steam%3A400"])),
            StartupOptions {
                launch_key: Some("steam:400".into()),
                autostart: false,
            }
        );
        assert_eq!(
            parse_startup_options(&args(&["raesir", "--launch", "epic:hades", "--autostart"])),
            StartupOptions {
                launch_key: Some("epic:hades".into()),
                autostart: true,
            }
        );
        assert_eq!(
            parse_startup_options(&args(&["raesir", "--launch=xbox:9P5786PJB9RP"])),
            StartupOptions {
                launch_key: Some("xbox:9P5786PJB9RP".into()),
                autostart: false,
            }
        );
    }
}
