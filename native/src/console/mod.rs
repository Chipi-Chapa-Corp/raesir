pub mod glyphs;
pub mod osk;

use crate::{
    CARD_POSTER_RATIO, Launcher, STORE_NAMES, STORES,
    backend::{PartitionChoice, rememberable_partition},
    game_activity::PlayButton,
    gamepad::{GlyphFamily, Pad},
    header::pill,
    icons::{icon, system_icon},
    library::{CompatibilityBadge, FerestreSetup},
    views,
};
use gpui::{prelude::*, *};
use raesir_backend::model::Os;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfTab {
    All,
    Installed,
    Owned,
    Subscriptions,
    Store,
}

impl ShelfTab {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Installed,
        Self::Owned,
        Self::Subscriptions,
        Self::Store,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Installed => "Installed",
            Self::Owned => "Owned",
            Self::Subscriptions => "Subscriptions",
            Self::Store => "Store",
        }
    }

    pub fn from_filters(access: u8, status: u8) -> Option<Self> {
        match (access, status) {
            (3, _) => Some(Self::Store),
            (_, 1) => Some(Self::Installed),
            (0, 0) => Some(Self::All),
            (1, 0) => Some(Self::Owned),
            (2, _) => Some(Self::Subscriptions),
            _ => None,
        }
    }

    pub fn to_filters(self) -> (u8, u8) {
        match self {
            Self::All => (0, 0),
            Self::Installed => (0, 1),
            Self::Owned => (1, 0),
            Self::Subscriptions => (2, 0),
            Self::Store => (3, 0),
        }
    }

    pub fn step(current: Option<Self>, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let idx = current
            .and_then(|tab| Self::ALL.iter().position(|&t| t == tab))
            .unwrap_or(0) as isize;
        let next = (idx + delta).rem_euclid(len) as usize;
        Self::ALL[next]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConsoleArea {
    Banners(usize),
    HeroActions(usize),
    #[default]
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterRowKind {
    Store,
    Access,
    Status,
    Os,
    Verification,
    Actions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterSheetState {
    pub row: usize,
    pub col: usize,
}

impl FilterSheetState {
    pub fn new() -> Self {
        Self { row: 0, col: 0 }
    }

    pub fn rows(show_stores: bool, show_verification: bool) -> Vec<FilterRowKind> {
        let mut rows = Vec::with_capacity(6);
        if show_stores {
            rows.push(FilterRowKind::Store);
        }
        rows.push(FilterRowKind::Access);
        rows.push(FilterRowKind::Status);
        rows.push(FilterRowKind::Os);
        if show_verification {
            rows.push(FilterRowKind::Verification);
        }
        rows.push(FilterRowKind::Actions);
        rows
    }

    pub fn row_len(kind: FilterRowKind, visible_stores: usize) -> usize {
        match kind {
            FilterRowKind::Store => visible_stores + 1,
            FilterRowKind::Access => 4,
            FilterRowKind::Status => 3,
            FilterRowKind::Os => 3,
            FilterRowKind::Verification => CompatibilityBadge::ALL.len() + 1,
            FilterRowKind::Actions => 5,
        }
    }

    pub fn step(
        &mut self,
        pad: Pad,
        show_stores: bool,
        visible_stores: usize,
        show_verification: bool,
    ) {
        let rows = Self::rows(show_stores, show_verification);
        if rows.is_empty() {
            return;
        }
        self.row = self.row.min(rows.len() - 1);
        let len = Self::row_len(rows[self.row], visible_stores).max(1);
        self.col = self.col.min(len - 1);
        match pad {
            Pad::Up => {
                self.row = if self.row == 0 {
                    rows.len() - 1
                } else {
                    self.row - 1
                };
            }
            Pad::Down => {
                self.row = (self.row + 1) % rows.len();
            }
            Pad::Left => {
                self.col = if self.col == 0 { len - 1 } else { self.col - 1 };
            }
            Pad::Right => {
                self.col = (self.col + 1) % len;
            }
            _ => return,
        }
        let next_len = Self::row_len(rows[self.row], visible_stores).max(1);
        self.col = self.col.min(next_len - 1);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeroActionKind {
    Play,
    Quit,
    DownloadPrimary,
    Install,
    LaunchModded,
    Details,
    Mods,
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
    },
    OpenUrl(String),
    StorePage,
    Uninstall,
}

#[derive(Clone, Debug)]
pub struct HeroAction {
    pub label: String,
    pub icon: &'static str,
    pub primary: bool,
    pub kind: HeroActionKind,
}

#[derive(Clone, Debug)]
pub enum BannerActionKind {
    EpicV2SignIn,
    EpicV2Install,
    Ferestre(FerestreSetup),
    SupportProject(&'static str),
    RememberPartition(String),
    DismissPartition(String),
    MountPartition(String),
}

#[derive(Clone, Debug)]
pub struct ConsoleBannerItem {
    pub title: String,
    pub detail: Option<String>,
    pub actions: Vec<(String, BannerActionKind)>,
}

pub struct ConsoleState {
    pub active: bool,
    pub area: ConsoleArea,
    pub selected: usize,
    pub selected_key: Option<String>,
    pub filter_sheet: Option<FilterSheetState>,
    pub rows: ListState,
    pub columns: usize,
    pub row_height: f32,
    pub last_backdrop: Option<Arc<RenderImage>>,
}

impl ConsoleState {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            area: ConsoleArea::Grid,
            selected: 0,
            selected_key: None,
            filter_sheet: None,
            rows: ListState::new(0, ListAlignment::Top, px(300.)),
            columns: 5,
            row_height: 0.,
            last_backdrop: None,
        }
    }

    pub fn sync_selection(&mut self, keys: &[&str]) {
        if keys.is_empty() {
            self.selected = 0;
            self.selected_key = None;
            return;
        }
        if let Some(key) = &self.selected_key
            && let Some(pos) = keys.iter().position(|k| k == key)
        {
            self.selected = pos;
            return;
        }
        self.selected = self.selected.min(keys.len() - 1);
        self.selected_key = Some(keys[self.selected].to_owned());
    }

    pub fn step_grid(
        &mut self,
        pad: Pad,
        total: usize,
        columns: usize,
        hero_actions: usize,
        banner_actions: usize,
    ) -> bool {
        let cols = columns.max(1);
        match self.area {
            ConsoleArea::Banners(idx) => match pad {
                Pad::Left if idx > 0 => {
                    self.area = ConsoleArea::Banners(idx - 1);
                    true
                }
                Pad::Right if idx + 1 < banner_actions => {
                    self.area = ConsoleArea::Banners(idx + 1);
                    true
                }
                Pad::Down => {
                    if hero_actions > 0 && total > 0 {
                        self.area = ConsoleArea::HeroActions(0);
                    } else if total > 0 {
                        self.area = ConsoleArea::Grid;
                    }
                    true
                }
                _ => false,
            },
            ConsoleArea::HeroActions(idx) => match pad {
                Pad::Left if idx > 0 => {
                    self.area = ConsoleArea::HeroActions(idx - 1);
                    true
                }
                Pad::Right if idx + 1 < hero_actions => {
                    self.area = ConsoleArea::HeroActions(idx + 1);
                    true
                }
                Pad::Up if banner_actions > 0 => {
                    self.area = ConsoleArea::Banners(0);
                    true
                }
                Pad::Down if total > 0 => {
                    self.area = ConsoleArea::Grid;
                    true
                }
                _ => false,
            },
            ConsoleArea::Grid => {
                if total == 0 {
                    if pad == Pad::Up && banner_actions > 0 {
                        self.area = ConsoleArea::Banners(0);
                        return true;
                    }
                    return false;
                }
                self.selected = self.selected.min(total - 1);
                match pad {
                    Pad::Left => {
                        if self.selected > 0 {
                            self.selected -= 1;
                            true
                        } else {
                            false
                        }
                    }
                    Pad::Right => {
                        if self.selected + 1 < total {
                            self.selected += 1;
                            true
                        } else {
                            false
                        }
                    }
                    Pad::Up => {
                        if self.selected >= cols {
                            self.selected -= cols;
                            true
                        } else if hero_actions > 0 {
                            self.area = ConsoleArea::HeroActions(0);
                            true
                        } else if banner_actions > 0 {
                            self.area = ConsoleArea::Banners(0);
                            true
                        } else {
                            false
                        }
                    }
                    Pad::Down => {
                        let next = self.selected + cols;
                        if next < total {
                            self.selected = next;
                            true
                        } else if self.selected / cols < (total - 1) / cols {
                            self.selected = total - 1;
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            }
        }
    }
}

impl Launcher {
    pub(crate) fn enter_console_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.console.active {
            return;
        }
        self.console.active = true;
        self.console.area = ConsoleArea::Grid;
        self.console.filter_sheet = None;
        self.menu = false;
        self.game_menu = None;
        self.desktop_pad.hide();
        self.sync_console_selection();
        self.reset_console_rows();
        self.scroll_console_to_selected();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn exit_console_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.console.active {
            return;
        }
        self.console.active = false;
        self.console.filter_sheet = None;
        self.osk = None;
        self.reset_rows();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn toggle_console_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.console.active {
            self.exit_console_mode(window, cx);
        } else {
            self.enter_console_mode(window, cx);
        }
    }

    pub(crate) fn sync_console_selection(&mut self) {
        let keys: Vec<String> = {
            let games = self.active_games();
            self.visible
                .iter()
                .filter_map(|&idx| games.get(idx).map(|g| g.source.key.clone()))
                .collect()
        };
        let key_refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        self.console.sync_selection(&key_refs);
        if let Some(backdrop) = self
            .visible
            .get(self.console.selected)
            .and_then(|&idx| self.active_games().get(idx))
            .and_then(|g| self.artwork_cache.backdrop_for(&g.source))
        {
            self.console.last_backdrop = Some(backdrop);
        }
    }

    pub(crate) fn reset_console_rows(&mut self) {
        let show_skeletons = (self.starting && self.games.is_empty())
            || (self.in_store_mode() && self.store_loading && self.store_games.is_empty());
        let count = if show_skeletons {
            15
        } else {
            self.visible.len()
        };
        let row_count = count.div_ceil(self.console.columns.max(1));
        self.console
            .rows
            .reset_with_uniform_height(row_count, px(self.console.row_height.max(1.)));
    }

    pub(crate) fn scroll_console_to_selected(&mut self) {
        if self.visible.is_empty() {
            return;
        }
        let row = self.console.selected / self.console.columns.max(1);
        self.console
            .rows
            .scroll_to_reveal_item(row);
    }

    pub(crate) fn console_focused_game_index(&self) -> Option<usize> {
        self.visible.get(self.console.selected).copied()
    }

    pub(crate) fn hero_actions_for(&self, game_idx: usize) -> Vec<HeroAction> {
        let Some(g) = self.active_games().get(game_idx) else {
            return Vec::new();
        };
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
        let can_mods = raesir_backend::mods::can_browse_mods(&g.source);
        let installable = scope != 2 && raesir_backend::actions::can_install(&g.source);
        let play_button = (scope != 2)
            .then(|| self.play_button(&g.source.key))
            .flatten();
        let unsupported = g.source.ferestre_unsupported_package;
        let progress = self.display_progress(&g.source.key);
        let working = progress
            .as_ref()
            .filter(|p| play_button.is_none() && !unsupported && crate::downloads::has_primary_action(p));
        let can_uninstall = installed_here
            && g.source.uninstall.is_some()
            && !progress.as_ref().is_some_and(|p| p.active())
            && play_button.is_none();

        let mut actions = Vec::new();
        if let Some(pb) = play_button {
            if pb.can_quit() {
                actions.push(HeroAction {
                    label: "Quit".into(),
                    icon: "stop",
                    primary: true,
                    kind: HeroActionKind::Quit,
                });
            }
        } else if let Some(prog) = working {
            actions.push(HeroAction {
                label: crate::downloads::button_label(prog),
                icon: crate::downloads::button_icon(prog),
                primary: true,
                kind: HeroActionKind::DownloadPrimary,
            });
        } else if playable {
            actions.push(HeroAction {
                label: "Play".into(),
                icon: "play",
                primary: true,
                kind: HeroActionKind::Play,
            });
        } else if installable {
            actions.push(HeroAction {
                label: "Install".into(),
                icon: "install",
                primary: true,
                kind: HeroActionKind::Install,
            });
        } else if let Some(listing) = store_listing {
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
                actions.push(HeroAction {
                    label: "Install free".into(),
                    icon: "install",
                    primary: true,
                    kind: HeroActionKind::SteamFreeInstall {
                        offer_key: offer.game.key.clone(),
                        appid,
                        title: offer.game.title.clone(),
                    },
                });
            } else if self.epic_v2_checkout_available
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
                actions.push(HeroAction {
                    label: "Get on Epic".into(),
                    icon: "store",
                    primary: true,
                    kind: HeroActionKind::EpicV2Checkout {
                        offer_key: offer.game.key.clone(),
                        namespace,
                        offer_id: offer.game.id.clone(),
                        title: offer.game.title.clone(),
                    },
                });
            } else if let Some(url) = listing.offers.iter().find_map(|offer| {
                match offer.game.store_page.as_ref().map(|a| &a.target) {
                    Some(raesir_backend::model::ActionTarget::Url { url }) => Some(url.clone()),
                    _ => None,
                }
            }) {
                actions.push(HeroAction {
                    label: "Store page".into(),
                    icon: "store",
                    primary: true,
                    kind: HeroActionKind::OpenUrl(url),
                });
            }
        }

        if modded && working.is_none() && play_button.is_none() {
            actions.push(HeroAction {
                label: "Play Modded".into(),
                icon: "mods",
                primary: false,
                kind: HeroActionKind::LaunchModded,
            });
        }

        actions.push(HeroAction {
            label: "Details".into(),
            icon: "eye",
            primary: actions.is_empty(),
            kind: HeroActionKind::Details,
        });

        if can_mods {
            actions.push(HeroAction {
                label: "Mods".into(),
                icon: "mods",
                primary: false,
                kind: HeroActionKind::Mods,
            });
        }

        if g.source.store_page.is_some() && store_listing.is_none() {
            actions.push(HeroAction {
                label: "Store".into(),
                icon: "store",
                primary: false,
                kind: HeroActionKind::StorePage,
            });
        }

        if can_uninstall {
            actions.push(HeroAction {
                label: "Uninstall".into(),
                icon: "trash",
                primary: false,
                kind: HeroActionKind::Uninstall,
            });
        }

        actions
    }

    pub(crate) fn run_hero_action(
        &mut self,
        game_idx: usize,
        kind: HeroActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.active_games().get(game_idx) else {
            return;
        };
        let key = game.source.key.clone();
        match kind {
            HeroActionKind::Play => self.action(key, "launch", cx),
            HeroActionKind::Quit => self.action(key, "quit", cx),
            HeroActionKind::DownloadPrimary => {
                if !self.primary_download_action(&key, cx) {
                    self.action(key, "install", cx);
                }
            }
            HeroActionKind::Install => self.action(key, "install", cx),
            HeroActionKind::LaunchModded => self.action(key, "launch-modded", cx),
            HeroActionKind::Details => self.open_details(&key, cx),
            HeroActionKind::Mods => self.open_mods(&key, window, cx),
            HeroActionKind::StorePage => self.action(key, "store", cx),
            HeroActionKind::Uninstall => self.action(key, "uninstall", cx),
            HeroActionKind::SteamFreeInstall {
                offer_key,
                appid,
                title,
            } => self.claim_steam_free(offer_key, appid, true, title, cx),
            HeroActionKind::EpicV2Checkout {
                offer_key,
                namespace,
                offer_id,
                title,
            } => self.checkout_epic_v2(offer_key, namespace, offer_id, title, cx),
            HeroActionKind::OpenUrl(url) => {
                if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                    cx.open_url(&url);
                }
            }
        }
    }

    pub(crate) fn console_banners(&self) -> Vec<ConsoleBannerItem> {
        let mut items = Vec::new();
        let scope = self.library_scope();
        let store = self.store.map(|s| STORES[s]);
        let runtime_progress = self
            .download_operations
            .get(raesir_backend::ferestre::RUNTIME_JOB);

        if store == Some("epic_v2")
            && scope != 2
            && let Some(status) = self
                .backend
                .provider_statuses()
                .into_iter()
                .find(|s| s.id == raesir_backend::providers::ProviderId::EpicV2)
        {
            let busy = self
                .provider_task
                .as_ref()
                .is_some_and(|(id, _, _)| *id == raesir_backend::providers::ProviderId::EpicV2);
            if !status.detected && status.managed_installable {
                items.push(ConsoleBannerItem {
                    title: "Epic Games Launcher v2 not installed".into(),
                    detail: None,
                    actions: if busy {
                        vec![]
                    } else {
                        vec![("Install Epic v2".into(), BannerActionKind::EpicV2Install)]
                    },
                });
            } else if status.detected && status.signed_in == Some(false) {
                items.push(ConsoleBannerItem {
                    title: "Sign in to Epic Games v2".into(),
                    detail: None,
                    actions: if busy {
                        vec![]
                    } else {
                        vec![("Sign in".into(), BannerActionKind::EpicV2SignIn)]
                    },
                });
            }
        }

        let mut ferestre_setup = self
            .report
            .as_ref()
            .and_then(|report| crate::library::ferestre_setup(report, scope, store));
        if self.host == Os::Linux && store == Some("xbox") && scope != 2 {
            if let Some((action, _)) = &self.ferestre_task
                && action.changes_cli()
            {
                ferestre_setup = Some(*action);
            } else if self
                .ferestre_task
                .as_ref()
                .is_some_and(|(action, _)| *action == FerestreSetup::MaintainRuntime)
                || runtime_progress.is_some_and(|state| {
                    state.operation == raesir_backend::steam_control::Operation::Update
                        && (state.active()
                            || state.phase == raesir_backend::steam_control::Phase::Failed)
                })
            {
                ferestre_setup = Some(FerestreSetup::MaintainRuntime);
            }
        }
        if let Some(setup) = ferestre_setup {
            let busy = self.ferestre_task.is_some();
            let (title, label) = match setup {
                FerestreSetup::Install => ("Xbox PC support available", "Set up Xbox"),
                FerestreSetup::SignIn => ("Microsoft sign-in required for Xbox", "Sign in to Xbox"),
                FerestreSetup::Runtime => ("Xbox runtime required", "Install runtime"),
                FerestreSetup::MaintainRuntime => ("Xbox runtime update", "Update or repair"),
                _ => ("Updating Xbox support…", "Working…"),
            };
            let mut actions = Vec::new();
            if !busy {
                actions.push((label.into(), BannerActionKind::Ferestre(setup)));
                if setup == FerestreSetup::Install {
                    actions.push((
                        "Xodus Nexus".into(),
                        BannerActionKind::SupportProject("nexus"),
                    ));
                }
            }
            items.push(ConsoleBannerItem {
                title: title.into(),
                detail: None,
                actions,
            });
        }

        let partition_choices = self.backend.partition_choices();
        let mount_failures = self.backend.partition_mount_failures();
        if let Some(report) = &self.report {
            for volume in report.volumes.iter().filter(|v| {
                !v.is_mounted()
                    && ["ntfs", "ext4", "btrfs", "linux"]
                        .contains(&v.filesystem.to_lowercase().as_str())
                    && !self.ignored_partitions.contains(&v.id)
                    && match partition_choices.get(&v.id) {
                        Some(PartitionChoice::Ignore) => false,
                        Some(PartitionChoice::Mount) => {
                            !self.syncing && mount_failures.contains_key(&v.id)
                        }
                        None => true,
                    }
            }) {
                let can_mount = self.host == Os::Linux
                    && raesir_backend::mount::mount_options(&volume.filesystem).is_some();
                let title = volume.label.clone().unwrap_or_else(|| {
                    if volume.os == Os::Windows || volume.filesystem.eq_ignore_ascii_case("ntfs") {
                        "Windows partition".into()
                    } else {
                        "Linux partition".into()
                    }
                });
                let mut actions = Vec::new();
                if self.host == Os::Linux && !self.syncing && !self.closing {
                    if can_mount {
                        actions.push((
                            "Mount".into(),
                            BannerActionKind::MountPartition(volume.id.clone()),
                        ));
                    }
                    if rememberable_partition(&volume.id) {
                        let checked = self.remember_partition(&volume.id);
                        actions.push((
                            if checked {
                                "Remember ✓".into()
                            } else {
                                "Remember".into()
                            },
                            BannerActionKind::RememberPartition(volume.id.clone()),
                        ));
                    }
                    actions.push((
                        "Dismiss".into(),
                        BannerActionKind::DismissPartition(volume.id.clone()),
                    ));
                }
                items.push(ConsoleBannerItem {
                    title,
                    detail: Some(volume.device.clone()).filter(|s| !s.is_empty()),
                    actions,
                });
            }
        }
        items
    }

    pub(crate) fn run_banner_action(&mut self, action: BannerActionKind, cx: &mut Context<Self>) {
        match action {
            BannerActionKind::EpicV2SignIn => self.sign_in_epic_v2(None, cx),
            BannerActionKind::EpicV2Install => {
                self.install_provider(raesir_backend::providers::ProviderId::EpicV2, cx)
            }
            BannerActionKind::Ferestre(setup) => self.configure_ferestre(setup, cx),
            BannerActionKind::SupportProject(proj) => self.support_project(proj, cx),
            BannerActionKind::RememberPartition(id) => {
                let checked = self.remember_partition(&id);
                self.remember_partitions.insert(id, !checked);
                cx.notify();
            }
            BannerActionKind::DismissPartition(id) => self.ignore_partition(id, cx),
            BannerActionKind::MountPartition(id) => self.mount(id, cx),
        }
    }

    pub(crate) fn on_console_pad(
        &mut self,
        pad: Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sheet) = self.console.filter_sheet.as_mut() {
            let visible_stores = self.backend.visible_stores();
            let show_stores = visible_stores.len() > 1;
            let show_verification = self.host == Os::Linux;
            match pad {
                Pad::Up | Pad::Down | Pad::Left | Pad::Right => {
                    sheet.step(pad, show_stores, visible_stores.len(), show_verification);
                    cx.notify();
                }
                Pad::B | Pad::Start => {
                    self.console.filter_sheet = None;
                    cx.notify();
                }
                Pad::A => {
                    let row = sheet.row;
                    let col = sheet.col;
                    self.activate_filter_sheet_item(row, col, window, cx);
                }
                _ => {}
            }
            return;
        }

        let banners = self.console_banners();
        let banner_actions: Vec<BannerActionKind> = banners
            .iter()
            .flat_map(|b| b.actions.iter().map(|(_, a)| a.clone()))
            .collect();
        let focused_game = self.console_focused_game_index();
        let hero_actions = focused_game
            .map(|idx| self.hero_actions_for(idx))
            .unwrap_or_default();

        match pad {
            Pad::Up | Pad::Down | Pad::Left | Pad::Right => {
                let total = self.visible.len();
                let cols = self.console.columns;
                if self.console.step_grid(
                    pad,
                    total,
                    cols,
                    hero_actions.len(),
                    banner_actions.len(),
                ) {
                    if let Some((key, backdrop)) = self
                        .visible
                        .get(self.console.selected)
                        .and_then(|&game_idx| self.active_games().get(game_idx))
                        .map(|game| {
                            (
                                game.source.key.clone(),
                                self.artwork_cache.backdrop_for(&game.source),
                            )
                        })
                    {
                        self.console.selected_key = Some(key);
                        if let Some(backdrop) = backdrop {
                            self.console.last_backdrop = Some(backdrop);
                        }
                    }
                    if self.console.area == ConsoleArea::Grid {
                        self.scroll_console_to_selected();
                    }
                    cx.notify();
                }
            }
            Pad::LB | Pad::RB => {
                let current = ShelfTab::from_filters(self.access, self.status);
                let next = ShelfTab::step(current, if pad == Pad::LB { -1 } else { 1 });
                let (access, status) = next.to_filters();
                self.access = access;
                self.status = status;
                if access == 3 {
                    self.os = 0;
                }
                self.console.area = ConsoleArea::Grid;
                self.filter(cx);
            }
            Pad::Start => {
                self.console.filter_sheet = Some(FilterSheetState::new());
                cx.notify();
            }
            Pad::Select => {
                if self.download_summary().is_some() {
                    self.toggle_downloads(cx);
                    self.desktop_pad.enter_downloads();
                } else {
                    self.menu = true;
                    self.desktop_pad.enter_settings();
                    cx.notify();
                }
            }
            Pad::Y => {
                self.open_osk(
                    if self.in_store_mode() {
                        "Search stores"
                    } else {
                        "Search library"
                    },
                    osk::OskTarget::LibrarySearch,
                    &self.query.clone(),
                    cx,
                );
            }
            Pad::X => {
                if let Some(game_idx) = focused_game
                    && let Some(game) = self.active_games().get(game_idx)
                {
                    let key = game.source.key.clone();
                    self.open_details(&key, cx);
                }
            }
            Pad::A => match self.console.area {
                ConsoleArea::Banners(idx) => {
                    if let Some(action) = banner_actions.get(idx).cloned() {
                        self.run_banner_action(action, cx);
                    }
                }
                ConsoleArea::HeroActions(idx) => {
                    if let Some(game_idx) = focused_game
                        && let Some(action) = hero_actions.get(idx)
                    {
                        self.run_hero_action(game_idx, action.kind.clone(), window, cx);
                    }
                }
                ConsoleArea::Grid => {
                    if let Some(game_idx) = focused_game
                        && let Some(first) = hero_actions.first()
                    {
                        self.run_hero_action(game_idx, first.kind.clone(), window, cx);
                    }
                }
            },
            Pad::B => {
                if !self.query.is_empty() {
                    self.search.update(cx, |s, cx| s.emplace("", cx));
                } else if self.console.area != ConsoleArea::Grid {
                    self.console.area = ConsoleArea::Grid;
                    cx.notify();
                }
            }
            Pad::ScrollUp => {
                self.console.step_grid(
                    Pad::Up,
                    self.visible.len(),
                    self.console.columns,
                    0,
                    0,
                );
                self.scroll_console_to_selected();
                cx.notify();
            }
            Pad::ScrollDown => {
                self.console.step_grid(
                    Pad::Down,
                    self.visible.len(),
                    self.console.columns,
                    0,
                    0,
                );
                self.scroll_console_to_selected();
                cx.notify();
            }
            _ => {}
        }
    }

    fn activate_filter_sheet_item(
        &mut self,
        row: usize,
        col: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible_stores = self.backend.visible_stores();
        let rows = FilterSheetState::rows(visible_stores.len() > 1, self.host == Os::Linux);
        let Some(&kind) = rows.get(row) else {
            return;
        };
        match kind {
            FilterRowKind::Store => {
                self.store = if col == 0 {
                    None
                } else {
                    visible_stores.get(col - 1).copied()
                };
                self.filter(cx);
            }
            FilterRowKind::Access => {
                self.access = (col as u8).min(3);
                if self.access == 3 {
                    self.status = 0;
                    self.os = 0;
                } else if self.access == 1
                    && self.store.is_some_and(|s| STORES[s] == "xbox")
                {
                    self.status = 0;
                }
                self.filter(cx);
            }
            FilterRowKind::Status => {
                self.status = (col as u8).min(2);
                self.filter(cx);
            }
            FilterRowKind::Os => {
                self.os = (col as u8).min(2);
                self.filter(cx);
            }
            FilterRowKind::Verification => {
                self.verification = if col == 0 {
                    None
                } else {
                    CompatibilityBadge::ALL.get(col - 1).copied()
                };
                self.filter(cx);
            }
            FilterRowKind::Actions => match col {
                0 => {
                    self.store = None;
                    self.access = 0;
                    self.status = 0;
                    self.os = 0;
                    self.verification = None;
                    self.search.update(cx, |s, cx| s.emplace("", cx));
                    self.filter(cx);
                }
                1 => {
                    self.console.filter_sheet = None;
                    self.sync(cx);
                }
                2 => {
                    self.console.filter_sheet = None;
                    self.downloads_open = true;
                    self.desktop_pad.enter_downloads();
                    cx.notify();
                }
                3 => {
                    self.console.filter_sheet = None;
                    self.menu = true;
                    self.desktop_pad.enter_settings();
                    cx.notify();
                }
                _ => {
                    self.exit_console_mode(window, cx);
                }
            },
        }
    }

    pub(crate) fn console_hints(&self, cx: &App) -> Vec<(Pad, &'static str)> {
        if self.osk.is_some() {
            return osk::OskState::hints().to_vec();
        }
        if self.confirm.is_some() {
            return vec![(Pad::A, "Confirm"), (Pad::B, "Cancel")];
        }
        if self.eac_modal.is_some() || self.providers_open || self.menu || self.downloads_open {
            return vec![(Pad::A, "Select"), (Pad::B, "Back")];
        }
        if self.console.filter_sheet.is_some() {
            return vec![(Pad::A, "Select"), (Pad::B, "Close")];
        }
        if let Some(mods) = &self.mods {
            return mods.read(cx).console_hints();
        }
        if let Some(details) = &self.details {
            return details.read(cx).console_hints();
        }
        let primary_label = self
            .console_focused_game_index()
            .and_then(|idx| self.hero_actions_for(idx).into_iter().next())
            .map(|a| match a.kind {
                HeroActionKind::Play => "Play",
                HeroActionKind::Quit => "Quit",
                HeroActionKind::Install | HeroActionKind::SteamFreeInstall { .. } => "Install",
                HeroActionKind::DownloadPrimary => "Download",
                HeroActionKind::Details => "Details",
                _ => "Open",
            })
            .unwrap_or("Select");
        match self.console.area {
            ConsoleArea::Banners(_) => vec![
                (Pad::A, "Run"),
                (Pad::Down, "Library"),
                (Pad::Start, "Filters"),
            ],
            ConsoleArea::HeroActions(_) => vec![
                (Pad::A, "Select"),
                (Pad::Down, "Shelf"),
                (Pad::Y, "Search"),
                (Pad::Start, "Filters"),
            ],
            ConsoleArea::Grid => vec![
                (Pad::A, primary_label),
                (Pad::X, "Details"),
                (Pad::Y, "Search"),
                (Pad::Start, "Filters"),
            ],
        }
    }

    pub(crate) fn render_console(
        &mut self,
        viewport: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_console_selection();
        let views::CardGrid {
            columns,
            width,
            row_height,
        } = views::CardGrid::new(viewport, self.zoom, 15.2, 3, CARD_POSTER_RATIO, false);
        if columns != self.console.columns || (row_height - self.console.row_height).abs() > 0.01 {
            self.console.columns = columns;
            self.console.row_height = row_height;
            self.reset_console_rows();
        }
        let family = self.gamepad_family;
        let focused_game_idx = self.console_focused_game_index();
        if let Some(idx) = focused_game_idx {
            crate::artwork::request(self, idx, cx);
            if !self.in_store_mode() {
                crate::compatibility::request(self, idx, cx);
            }
            if let Some(backdrop) = self
                .active_games()
                .get(idx)
                .and_then(|game| self.artwork_cache.backdrop_for(&game.source))
            {
                self.console.last_backdrop = Some(backdrop);
            }
        }

        let backdrop_img = self.console.last_backdrop.clone();
        let active_tab = ShelfTab::from_filters(self.access, self.status);
        let banners = self.console_banners();
        let hero_actions = focused_game_idx
            .map(|idx| self.hero_actions_for(idx))
            .unwrap_or_default();

        let top_bar = self.render_console_top_bar(family, active_tab, cx);
        let banner_strip = self.render_console_banners(&banners, cx);
        let hero_stage = self.render_console_hero(focused_game_idx, &hero_actions, cx);

        let this = cx.weak_entity();
        let selected_index = self.console.selected;
        let grid_focused = self.console.area == ConsoleArea::Grid
            && self.console.filter_sheet.is_none()
            && self.osk.is_none()
            && !self.menu
            && !self.downloads_open
            && !self.providers_open
            && self.eac_modal.is_none()
            && self.confirm.is_none();

        let shelf_rows = list(self.console.rows.clone(), move |row, _, cx| {
            this.update(cx, |this, cx| {
                let start = row * columns;
                let indices: Vec<(usize, usize)> = this
                    .visible
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(columns)
                    .map(|(vis_pos, &game_idx)| (vis_pos, game_idx))
                    .collect();
                for &(_, game_idx) in &indices {
                    if !this.in_store_mode() {
                        crate::compatibility::request(this, game_idx, cx);
                    }
                    crate::artwork::request(this, game_idx, cx);
                }
                let show_skeletons = (this.starting && this.games.is_empty())
                    || (this.in_store_mode()
                        && this.store_loading
                        && this.store_games.is_empty());
                div()
                    .flex()
                    .w_full()
                    .h(px(row_height))
                    .gap(rems(1.25))
                    .px(rems(1.5))
                    .pb(rems(1.15))
                    .when(show_skeletons, |d| {
                        d.children((0..columns).map(|_| {
                            views::ArtworkCard::skeleton(width, CARD_POSTER_RATIO, false)
                        }))
                    })
                    .children(indices.into_iter().map(|(vis_pos, game_idx)| {
                        let focused = grid_focused && vis_pos == selected_index;
                        this.console_card(vis_pos, game_idx, width, focused, cx)
                    }))
                    .into_any_element()
            })
            .unwrap_or_else(|_| div().into_any_element())
        })
        .size_full();

        let empty = !self.starting
            && self.visible.is_empty()
            && !(self.in_store_mode() && self.store_loading);

        let filter_overlay = self
            .console
            .filter_sheet
            .clone()
            .map(|sheet| self.render_console_filter_sheet(&sheet, cx));

        let show_window_controls = crate::client_titlebar(window) && !window.is_fullscreen();

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x060807))
            .when_some(backdrop_img, |d, image| {
                d.child(
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .child(
                div().absolute().inset_0().bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0x06090758), 0.0),
                    linear_color_stop(rgba(0x050806e0), 0.78),
                )),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .pt(if show_window_controls {
                        rems(1.0)
                    } else {
                        rems(0.9)
                    })
                    .pb(rems(3.8))
                    .child(top_bar)
                    .when_some(banner_strip, |d, strip| d.child(strip))
                    .child(hero_stage)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(shelf_rows)
                            .when(empty, |d| {
                                d.child(
                                    views::empty_state(
                                        if self.in_store_mode() {
                                            "No store results"
                                        } else if self.games.is_empty() {
                                            "No games found"
                                        } else {
                                            "No matching games"
                                        },
                                        Some("Press Menu to adjust filters or Y to search."),
                                        None,
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                            }),
                    ),
            )
            .when_some(filter_overlay, |d, overlay| d.child(overlay))
            .into_any_element()
    }

    fn render_console_top_bar(
        &self,
        family: GlyphFamily,
        active_tab: Option<ShelfTab>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut active_chips: Vec<String> = Vec::new();
        if let Some(store) = self.store {
            active_chips.push(STORE_NAMES[store].to_owned());
        }
        if self.os == 1 {
            active_chips.push("This OS".into());
        } else if self.os == 2 {
            active_chips.push("Other OS".into());
        }
        if let Some(badge) = self.active_verification() {
            active_chips.push(match badge {
                CompatibilityBadge::Tick => "Verified".into(),
                CompatibilityBadge::Happy => "Playable".into(),
                CompatibilityBadge::Sick => "Silver/Bronze".into(),
                CompatibilityBadge::Sad => "Unsupported".into(),
            });
        }
        if !self.query.trim().is_empty() {
            active_chips.push(format!("\"{}\"", self.query.trim()));
        }
        let downloads_summary = self.download_summary();

        div()
            .w_full()
            .px(rems(1.5))
            .pb(rems(0.75))
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(0.8))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .min_w_0()
                    .child(
                        pill()
                            .px(rems(0.45))
                            .py(rems(0.28))
                            .gap(rems(0.3))
                            .child(glyphs::glyph_badge(family, Pad::LB))
                            .children(ShelfTab::ALL.into_iter().map(|tab| {
                                let selected = active_tab == Some(tab);
                                div()
                                    .id(("console-tab", tab as usize))
                                    .px(rems(0.75))
                                    .py(rems(0.32))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_size(rems(0.95))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if selected {
                                        rgba(0x9ff4bcdd)
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if selected {
                                        rgb(0x16261d)
                                    } else {
                                        rgb(0xdbe8e1)
                                    })
                                    .when(!selected, |d| d.hover(|s| s.bg(rgba(0xffffff1a))))
                                    .child(tab.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let (access, status) = tab.to_filters();
                                        this.access = access;
                                        this.status = status;
                                        if access == 3 {
                                            this.os = 0;
                                        }
                                        this.filter(cx);
                                    }))
                            }))
                            .child(glyphs::glyph_badge(family, Pad::RB)),
                    )
                    .when(!active_chips.is_empty(), |d| {
                        d.child(
                            pill()
                                .id("console-active-filters")
                                .px(rems(0.75))
                                .py(rems(0.32))
                                .gap(rems(0.45))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x2f3532c8)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.console.filter_sheet = Some(FilterSheetState::new());
                                    cx.notify();
                                }))
                                .children(active_chips.into_iter().map(|chip| {
                                    div()
                                        .text_size(rems(0.88))
                                        .text_color(rgb(glyphs::FOCUS_ACCENT))
                                        .child(chip)
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap(rems(0.5))
                    .when_some(downloads_summary, |d, label| {
                        d.child(
                            crate::downloads::queue_pill(
                                label,
                                self.downloads_open,
                                self.downloads_bounds.clone(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_downloads(cx))),
                        )
                    })
                    .child(
                        pill()
                            .px(rems(0.35))
                            .py(rems(0.25))
                            .gap(rems(0.2))
                            .child(
                                crate::header::button_tooltip(
                                    crate::header::button("console-search-btn", "search", false),
                                    "Search",
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let current = this.query.clone();
                                    this.open_osk(
                                        if this.in_store_mode() {
                                            "Search stores"
                                        } else {
                                            "Search library"
                                        },
                                        osk::OskTarget::LibrarySearch,
                                        &current,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                crate::header::button_tooltip(
                                    crate::header::button(
                                        "console-filters-btn",
                                        "all",
                                        self.console.filter_sheet.is_some(),
                                    ),
                                    "Filters",
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.console.filter_sheet = Some(FilterSheetState::new());
                                    cx.notify();
                                })),
                            )
                            .child(
                                crate::header::refresh_button(
                                    "console-sync",
                                    "Refresh games",
                                    crate::header::BUTTON_WIDTH,
                                    self.syncing,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                            )
                            .child(crate::header::settings_button(
                                cx.weak_entity(),
                                crate::header::BUTTON_WIDTH,
                                self.menu,
                                Some(self.settings_bounds.clone()),
                            ))
                            .child(
                                crate::header::button_tooltip(
                                    crate::header::button("console-exit-btn", "restore", false),
                                    "Exit Console Mode",
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.exit_console_mode(window, cx);
                                })),
                            ),
                    ),
            )
    }

    fn render_console_banners(
        &self,
        banners: &[ConsoleBannerItem],
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if banners.is_empty() {
            return None;
        }
        let focused_banner_action = match self.console.area {
            ConsoleArea::Banners(idx) => Some(idx),
            _ => None,
        };
        let mut flat_idx = 0usize;
        let mut strip = div()
            .w_full()
            .px(rems(1.5))
            .pb(rems(0.6))
            .flex()
            .flex_col()
            .gap(rems(0.4));
        for (b_idx, banner) in banners.iter().enumerate() {
            let mut row = pill()
                .w_full()
                .rounded(rems(1.1))
                .px(rems(1.))
                .py(rems(0.45))
                .gap(rems(0.75))
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.6))
                        .min_w_0()
                        .child(icon("warning").size(rems(1.15)).text_color(rgb(0xffcf70)))
                        .child(
                            div()
                                .text_size(rems(0.95))
                                .font_weight(FontWeight::MEDIUM)
                                .child(banner.title.clone()),
                        )
                        .when_some(banner.detail.clone(), |d, detail| {
                            d.child(
                                div()
                                    .text_size(rems(0.88))
                                    .text_color(rgb(0xb2c7bc))
                                    .child(detail),
                            )
                        }),
                );
            let mut actions_div = div().flex().items_center().gap(rems(0.4)).flex_none();
            for (a_idx, (label, kind)) in banner.actions.iter().enumerate() {
                let is_focused = focused_banner_action == Some(flat_idx);
                let kind_clone = kind.clone();
                actions_div = actions_div.child(
                    views::banner_button(("console-banner-act", b_idx * 16 + a_idx), label.clone())
                        .when(is_focused, |d| {
                            d.bg(rgb(glyphs::FOCUS_ACCENT))
                                .text_color(rgb(0x16261d))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run_banner_action(kind_clone.clone(), cx);
                        })),
                );
                flat_idx += 1;
            }
            row = row.child(actions_div);
            strip = strip.child(row);
        }
        Some(strip)
    }

    fn render_console_hero(
        &self,
        focused_game_idx: Option<usize>,
        hero_actions: &[HeroAction],
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(game_idx) = focused_game_idx else {
            return div().h(rems(1.5));
        };
        let Some(game) = self.active_games().get(game_idx) else {
            return div().h(rems(1.5));
        };
        let scope = self.library_scope();
        let installed = game.installed(scope, self.host);
        let compat = self.compatibility.card_badge(game, self.host);
        let progress = self.display_progress(&game.source.key);
        let play_button = self.play_button(&game.source.key);
        let store_name = STORE_NAMES[game.store];
        let store_icon = STORES[game.store];
        let focused_action = match self.console.area {
            ConsoleArea::HeroActions(idx) => Some(idx),
            _ => None,
        };

        let status_label = if let Some(PlayButton::Quit | PlayButton::Quitting) = play_button {
            Some("Running")
        } else if play_button.is_some() {
            Some("Launching…")
        } else if installed == 1 {
            Some("Installed")
        } else if installed == 2 {
            Some("Installed on another OS")
        } else if self.in_store_mode() {
            Some("Store")
        } else {
            Some("Available")
        };

        div()
            .w_full()
            .px(rems(2.0))
            .pt(rems(0.6))
            .pb(rems(1.1))
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.55))
                    .flex_wrap()
                    .child(
                        pill()
                            .px(rems(0.65))
                            .py(rems(0.25))
                            .gap(rems(0.4))
                            .child(icon(store_icon).size(rems(1.1)))
                            .child(div().text_size(rems(0.88)).child(store_name)),
                    )
                    .when_some(status_label, |d, label| {
                        d.child(
                            pill()
                                .px(rems(0.65))
                                .py(rems(0.25))
                                .text_size(rems(0.88))
                                .text_color(if installed == 1 {
                                    rgb(glyphs::FOCUS_ACCENT)
                                } else {
                                    rgb(0xcbdad2)
                                })
                                .child(label),
                        )
                    })
                    .when_some(compat, |d, (badge, reason)| {
                        d.child(
                            pill()
                                .px(rems(0.65))
                                .py(rems(0.25))
                                .gap(rems(0.35))
                                .child(badge.icon().size(rems(1.05)))
                                .child(
                                    div()
                                        .text_size(rems(0.85))
                                        .text_color(rgb(0xd4e2da))
                                        .child(reason),
                                ),
                        )
                    })
                    .when(game.source.game_pass, |d| {
                        d.child(
                            pill()
                                .px(rems(0.6))
                                .py(rems(0.25))
                                .gap(rems(0.35))
                                .child(icon("game-pass").size(rems(1.05)))
                                .child(div().text_size(rems(0.85)).child("Game Pass")),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(rems(2.35))
                    .line_height(rems(2.7))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xf4faf6))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(game.title.clone()),
            )
            .when_some(
                progress.filter(|p| p.active() || p.phase == raesir_backend::steam_control::Phase::Paused),
                |d, prog| {
                    let frac = prog.percent.map_or(0., |p| f32::from(p) / 100.).clamp(0., 1.);
                    d.child(
                        div()
                            .w(rems(26.))
                            .max_w(relative(0.9))
                            .flex()
                            .flex_col()
                            .gap(rems(0.25))
                            .child(
                                div()
                                    .text_size(rems(0.88))
                                    .text_color(rgb(0xc6d9cf))
                                    .child(prog.label()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(rems(0.35))
                                    .rounded_full()
                                    .bg(rgba(0xffffff22))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(frac as f32))
                                            .rounded_full()
                                            .bg(rgb(glyphs::FOCUS_ACCENT)),
                                    ),
                            ),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.55))
                    .flex_wrap()
                    .children(hero_actions.iter().enumerate().map(|(idx, action)| {
                        let focused = focused_action == Some(idx);
                        let kind = action.kind.clone();
                        let primary_style = action.primary || focused;
                        let icon_color = if primary_style { 0x16261d } else { 0xf0f8f3 };
                        div()
                            .id(("console-hero-action", idx))
                            .flex()
                            .items_center()
                            .gap(rems(0.45))
                            .px(rems(1.05))
                            .py(rems(0.5))
                            .rounded_full()
                            .cursor_pointer()
                            .font_weight(if primary_style {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_size(rems(0.98))
                            .when(focused, |d| {
                                d.bg(rgb(glyphs::FOCUS_ACCENT))
                                    .text_color(rgb(0x16261d))
                                    .border_2()
                                    .border_color(rgb(0xffffff))
                            })
                            .when(!focused && action.primary, |d| {
                                d.bg(rgba(0xe3f2eaeb))
                                    .text_color(rgb(0x16261d))
                                    .hover(|s| s.bg(rgb(0xf4faf6)))
                            })
                            .when(!focused && !action.primary, |d| {
                                d.bg(rgba(0x1f2422b8))
                                    .text_color(rgb(0xf0f8f3))
                                    .border_1()
                                    .border_color(rgba(0xffffff1a))
                                    .hover(|s| s.bg(rgba(0x313834d8)))
                            })
                            .child(icon(action.icon).size(rems(1.1)).text_color(rgb(icon_color)))
                            .child(action.label.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_hero_action(game_idx, kind.clone(), window, cx);
                            }))
                    })),
            )
    }

    fn console_card(
        &mut self,
        vis_pos: usize,
        game_idx: usize,
        width: f32,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let g = &self.active_games()[game_idx];
        let scope = self.library_scope();
        let installed = g.installed(scope, self.host);
        let installed_here = installed == 1;
        let dimmed = !installed_here && !focused;
        let compat = self.compatibility.card_badge(g, self.host);
        let title = g.title.clone();
        let cover = g.card_poster.clone();
        let key = g.source.key.clone();
        let store_icon = STORES[g.store];
        let game_pass = g.source.game_pass;
        let foreign_os = (installed == 2)
            .then(|| g.foreign_install_badge(self.host))
            .flatten();

        let tilt_id = 100_000 + game_idx as u64;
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

        let badges = div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .top(rems(0.45))
                    .left(rems(0.45))
                    .flex()
                    .items_center()
                    .gap(rems(0.25))
                    .child(
                        div()
                            .size(rems(1.8))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgba(0x101010b8))
                            .child(icon(store_icon)),
                    )
                    .when_some(compat, |d, (badge, _)| {
                        d.child(
                            div()
                                .size(rems(1.8))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x101010b8))
                                .child(badge.icon().size(rems(1.3))),
                        )
                    }),
            )
            .when(game_pass, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(rems(0.45))
                        .left(rems(0.45))
                        .size(rems(1.8))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x101010b8))
                        .child(icon("game-pass")),
                )
            })
            .when_some(foreign_os, |d, os| {
                d.child(
                    div()
                        .absolute()
                        .top(rems(0.45))
                        .right(rems(0.45))
                        .size(rems(1.8))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x101010b8))
                        .child(
                            system_icon(if os == Os::Linux { "linux" } else { "windows" })
                                .size(rems(1.2)),
                        ),
                )
            });

        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let move_bounds = bounds.clone();
        let card = views::ArtworkCard {
            width,
            ratio: CARD_POSTER_RATIO,
            title,
            cover,
            dimmed,
            show_title: false,
            tilt,
            warped,
        }
        .render(("console-poster", game_idx), Some(badges), None, self.zoom);

        div()
            .id(("console-card", game_idx))
            .relative()
            .rounded(rems(0.85))
            .when(focused, |d| {
                d.shadow_lg().child(
                    div()
                        .absolute()
                        .inset(px(-3.))
                        .rounded(rems(0.95))
                        .border_2()
                        .border_color(rgb(glyphs::FOCUS_ACCENT)),
                )
            })
            .child(card)
            .on_prepaint(move |paint, _, _| bounds.set(paint.bounds))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                let rect = move_bounds.get();
                let w = f32::from(rect.size.width);
                let h = f32::from(rect.size.height);
                if w > 0. && h > 0. {
                    let nx = ((f32::from(event.position.x - rect.origin.x) / w) * 2. - 1.)
                        .clamp(-1., 1.);
                    let ny = ((f32::from(event.position.y - rect.origin.y) / h) * 2. - 1.)
                        .clamp(-1., 1.);
                    this.card_tilt
                        .hover_at(tilt_id, nx, ny, window, cx, |this| &mut this.card_tilt);
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered {
                    if this.console.selected != vis_pos {
                        this.console.selected = vis_pos;
                        this.console.selected_key = Some(key.clone());
                        if let Some(backdrop) = this
                            .active_games()
                            .get(game_idx)
                            .and_then(|g| this.artwork_cache.backdrop_for(&g.source))
                        {
                            this.console.last_backdrop = Some(backdrop);
                        }
                        cx.notify();
                    }
                } else {
                    this.card_tilt
                        .leave(tilt_id, window, cx, |this| &mut this.card_tilt);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.console.selected = vis_pos;
                if let Some(game) = this.active_games().get(game_idx) {
                    let key = game.source.key.clone();
                    this.console.selected_key = Some(key.clone());
                    this.open_details(&key, cx);
                }
            }))
    }

    fn render_console_filter_sheet(
        &self,
        sheet: &FilterSheetState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let visible_stores = self.backend.visible_stores();
        let rows = FilterSheetState::rows(visible_stores.len() > 1, self.host == Os::Linux);

        let chip = |id: ElementId, label: String, selected: bool, focused: bool| {
            div()
                .id(id)
                .px(rems(0.85))
                .py(rems(0.45))
                .rounded_full()
                .cursor_pointer()
                .text_size(rems(0.95))
                .when(focused, |d| {
                    d.bg(rgb(glyphs::FOCUS_ACCENT))
                        .text_color(rgb(0x16261d))
                        .font_weight(FontWeight::BOLD)
                        .border_2()
                        .border_color(rgb(0xffffff))
                })
                .when(!focused && selected, |d| {
                    d.bg(rgba(0x9ff4bc38))
                        .text_color(rgb(glyphs::FOCUS_ACCENT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .border_1()
                        .border_color(rgba(0x9ff4bc80))
                })
                .when(!focused && !selected, |d| {
                    d.bg(rgba(0xffffff12))
                        .text_color(rgb(0xe0eae4))
                        .hover(|s| s.bg(rgba(0xffffff22)))
                })
                .child(label)
        };

        let mut panel = pill()
            .id("console-filters-sheet")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(rems(46.))
            .max_w(relative(0.94))
            .max_h(relative(0.82))
            .overflow_y_scroll()
            .rounded(rems(1.6))
            .p(rems(1.6))
            .bg(rgba(0x161a18ee))
            .border_1()
            .border_color(rgba(0xffffff1a))
            .shadow_lg()
            .flex_col()
            .items_stretch()
            .gap(rems(1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(1.25))
                            .child("Filters & Menu"),
                    )
                    .child(
                        crate::header::button("close-console-filters", "close", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.console.filter_sheet = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );

        for (r_idx, kind) in rows.iter().copied().enumerate() {
            let title = match kind {
                FilterRowKind::Store => "Platform",
                FilterRowKind::Access => "Access",
                FilterRowKind::Status => "Installation",
                FilterRowKind::Os => "Operating System",
                FilterRowKind::Verification => "Linux Compatibility",
                FilterRowKind::Actions => "Quick Actions",
            };
            let items: Vec<(String, bool)> = match kind {
                FilterRowKind::Store => {
                    let mut v = vec![("All platforms".to_owned(), self.store.is_none())];
                    for &s in &visible_stores {
                        v.push((STORE_NAMES[s].to_owned(), self.store == Some(s)));
                    }
                    v
                }
                FilterRowKind::Access => vec![
                    ("All games".into(), self.access == 0),
                    ("Owned".into(), self.access == 1),
                    ("Subscriptions".into(), self.access == 2),
                    ("Store search".into(), self.access == 3),
                ],
                FilterRowKind::Status => vec![
                    ("All".into(), self.status == 0),
                    ("Installed".into(), self.status == 1),
                    ("Available".into(), self.status == 2),
                ],
                FilterRowKind::Os => vec![
                    ("All OS".into(), self.os == 0),
                    ("This OS".into(), self.os == 1),
                    ("Other OS".into(), self.os == 2),
                ],
                FilterRowKind::Verification => {
                    let mut v = vec![("All ratings".to_owned(), self.verification.is_none())];
                    for badge in CompatibilityBadge::ALL {
                        let label = match badge {
                            CompatibilityBadge::Tick => "Verified / Platinum",
                            CompatibilityBadge::Happy => "Playable / Gold",
                            CompatibilityBadge::Sick => "Silver / Bronze",
                            CompatibilityBadge::Sad => "Unsupported",
                        };
                        v.push((label.to_owned(), self.verification == Some(badge)));
                    }
                    v
                }
                FilterRowKind::Actions => vec![
                    ("Reset filters".into(), false),
                    ("Refresh library".into(), false),
                    ("Downloads".into(), false),
                    ("Settings".into(), false),
                    ("Exit Console Mode".into(), false),
                ],
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.45))
                    .child(
                        div()
                            .text_size(rems(0.88))
                            .text_color(rgb(0xaabdb4))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(rems(0.45))
                            .children(items.into_iter().enumerate().map(|(c_idx, (label, sel))| {
                                let focused = sheet.row == r_idx && sheet.col == c_idx;
                                chip(("filter-chip", r_idx * 16 + c_idx).into(), label, sel, focused)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_filter_sheet_item(r_idx, c_idx, window, cx);
                                    }))
                            })),
                    ),
            );
        }

        div()
            .id("console-filters-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000072))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.console.filter_sheet = None;
                    cx.notify();
                }),
            )
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ConsoleArea, ConsoleState, FilterSheetState, ShelfTab};
    use crate::gamepad::Pad;

    #[test]
    fn shelf_tabs_cycle_and_round_trip_filters() {
        assert_eq!(ShelfTab::step(Some(ShelfTab::All), 1), ShelfTab::Installed);
        assert_eq!(ShelfTab::step(Some(ShelfTab::All), -1), ShelfTab::Store);
        assert_eq!(ShelfTab::step(Some(ShelfTab::Store), 1), ShelfTab::All);
        for tab in ShelfTab::ALL {
            let (access, status) = tab.to_filters();
            assert_eq!(ShelfTab::from_filters(access, status), Some(tab));
        }
        assert_eq!(ShelfTab::from_filters(1, 1), Some(ShelfTab::Installed));
        assert_eq!(ShelfTab::from_filters(0, 2), None);
    }

    #[test]
    fn console_state_traverses_grid_hero_and_banners() {
        let mut state = ConsoleState::new(true);
        state.sync_selection(&["a", "b", "c", "d", "e", "f", "g"]);
        assert_eq!(state.selected, 0);
        assert!(state.step_grid(Pad::Right, 7, 3, 2, 1));
        assert_eq!(state.selected, 1);
        assert!(state.step_grid(Pad::Down, 7, 3, 2, 1));
        assert_eq!(state.selected, 4);
        assert!(state.step_grid(Pad::Down, 7, 3, 2, 1));
        assert_eq!(state.selected, 6);
        assert!(state.step_grid(Pad::Up, 7, 3, 2, 1));
        assert_eq!(state.selected, 3);
        assert!(state.step_grid(Pad::Up, 7, 3, 2, 1));
        assert_eq!(state.selected, 0);
        assert!(state.step_grid(Pad::Up, 7, 3, 2, 1));
        assert_eq!(state.area, ConsoleArea::HeroActions(0));
        assert!(state.step_grid(Pad::Right, 7, 3, 2, 1));
        assert_eq!(state.area, ConsoleArea::HeroActions(1));
        assert!(state.step_grid(Pad::Up, 7, 3, 2, 1));
        assert_eq!(state.area, ConsoleArea::Banners(0));
        assert!(state.step_grid(Pad::Down, 7, 3, 2, 1));
        assert_eq!(state.area, ConsoleArea::HeroActions(0));
        assert!(state.step_grid(Pad::Down, 7, 3, 2, 1));
        assert_eq!(state.area, ConsoleArea::Grid);
    }

    #[test]
    fn console_selection_preserves_game_key_when_order_changes() {
        let mut state = ConsoleState::new(true);
        state.sync_selection(&["g1", "g2", "g3"]);
        state.selected = 2;
        state.selected_key = Some("g3".into());
        state.sync_selection(&["g3", "g1", "g2"]);
        assert_eq!(state.selected, 0);
        assert_eq!(state.selected_key.as_deref(), Some("g3"));
    }

    #[test]
    fn filter_sheet_wraps_and_clamps_columns_across_rows() {
        let mut sheet = FilterSheetState::new();
        sheet.step(Pad::Left, true, 3, true);
        assert_eq!((sheet.row, sheet.col), (0, 3));
        sheet.step(Pad::Down, true, 3, true);
        assert_eq!((sheet.row, sheet.col), (1, 3));
        sheet.step(Pad::Down, true, 3, true);
        assert_eq!((sheet.row, sheet.col), (2, 2));
        sheet.step(Pad::Up, true, 3, true);
        assert_eq!((sheet.row, sheet.col), (1, 2));
        sheet.step(Pad::Up, true, 3, true);
        assert_eq!((sheet.row, sheet.col), (0, 2));
        sheet.step(Pad::Up, true, 3, true);
        assert_eq!(sheet.row, 5);
    }

    #[test]
    fn empty_console_grid_still_reaches_banners_and_filter_rows_adapt_to_platform() {
        let mut state = ConsoleState::new(true);
        state.sync_selection(&[]);
        assert_eq!(state.selected, 0);
        assert_eq!(state.selected_key, None);
        assert!(state.step_grid(Pad::Up, 0, 5, 0, 2));
        assert_eq!(state.area, ConsoleArea::Banners(0));
        assert!(state.step_grid(Pad::Right, 0, 5, 0, 2));
        assert_eq!(state.area, ConsoleArea::Banners(1));

        let win_rows = FilterSheetState::rows(false, false);
        assert_eq!(win_rows.len(), 4);
        assert!(!win_rows.contains(&super::FilterRowKind::Store));
        assert!(!win_rows.contains(&super::FilterRowKind::Verification));
    }
}
