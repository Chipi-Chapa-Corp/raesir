use crate::{
    Launcher,
    backend::Backend,
    header::{self, SearchSize, bar, button, filter_button, item_action, pill, spinner},
    icons::icon,
    views::{ArtworkCard, CardGrid, CardTilt},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, TextChanged, text_input};
use raesir_backend::{
    model::LibraryGame,
    mods::{CatalogOrder, Profile, Snapshot},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

mod discovery;
mod manage_ui;
mod nexus_ui;
mod options_ui;
mod profile_ui;
pub(crate) mod thumbnails;

#[derive(Clone)]
struct Row {
    id: String,
    title: String,
    owner: String,
    description: String,
    version: String,
    available_version: String,
    page: Option<String>,
    installed: bool,
    enabled: bool,
    dependency: bool,
    search: String,
    remote: bool,
    local_tail: bool,
    icon: String,
    source: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ModKindFilter {
    All,
    #[default]
    Mods,
    Dependencies,
}

impl ModKindFilter {
    fn matches(self, dependency: bool) -> bool {
        match self {
            Self::All => true,
            Self::Mods => !dependency,
            Self::Dependencies => dependency,
        }
    }
}

impl Row {
    fn artwork_key(&self) -> &str {
        if self.icon.is_empty() {
            &self.id
        } else {
            &self.icon
        }
    }
}

pub(crate) fn related_mod_source(id: &str) -> &'static str {
    match id.split_once(':').map(|(source, _)| source) {
        Some("raesir" | "recipe") => "Raesir",
        Some("nexus") => "Nexus Mods",
        Some("workshop") => "Steam Workshop",
        Some("modworkshop") => "ModWorkshop",
        Some("gamebanana") => "GameBanana",
        Some("hexium") => "Hexium",
        _ => "Thunderstore",
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ModAction {
    Install,
    Uninstall,
    SignIn,
    Import,
}

impl ModAction {
    pub fn button(
        self,
        id: impl Into<ElementId>,
        busy: bool,
        compact: bool,
        unavailable: Option<&str>,
    ) -> Stateful<Div> {
        let (label, glyph) = match self {
            Self::Install => ("Install", "install"),
            Self::Uninstall => ("Uninstall", "trash"),
            Self::SignIn => ("Sign in to install", "external"),
            Self::Import => ("Import downloaded archive", "more"),
        };
        let disabled = unavailable.is_some() && !busy;
        let primary = !disabled && !matches!(self, Self::Uninstall);
        let color = if primary { 0x202020 } else { 0xf0f0f0 };
        let button = if disabled {
            header::button_shell(id, false)
                .role(Role::Button)
                .text_color(rgb(color))
                .bg(rgba(0x1c1c1cb8))
                .opacity(0.55)
                .cursor_default()
        } else {
            item_action(id, primary)
        };
        header::button_tooltip(
            button,
            if busy {
                "Working…"
            } else {
                unavailable.unwrap_or(label)
            },
        )
        .aria_disabled(busy || disabled)
        .child(if busy {
            header::spinner_colored("mod-action-busy", 1.2, color)
        } else {
            icon(glyph).text_color(rgb(color)).into_any_element()
        })
        .when(!busy && !compact, |d| {
            d.w_auto().px(rems(0.7)).gap(rems(0.35)).child(label)
        })
    }
}

pub struct ModBrowser {
    owner: WeakEntity<Launcher>,
    backend: Arc<Backend>,
    game: LibraryGame,
    discovery: discovery::Discovery,
    nexus_revision: u64,
    order: CatalogOrder,
    source_filter: Option<&'static str>,
    catalog_task: Option<Task<()>>,
    snapshot: Option<Snapshot>,
    modde_profile: Option<Profile>,
    workshop_installed: HashSet<u64>,
    search: Entity<EditableTextState>,
    _search_changed: Subscription,
    _search_focus_subscriptions: [Subscription; 2],
    search_size: SearchSize,
    query: String,
    filter: u8,
    kind_filter: ModKindFilter,
    all_rows: Vec<Row>,
    rows: Vec<usize>,
    scroll: UniformListScrollHandle,
    pad_focus: Option<usize>,
    pad_search_open: bool,
    profile_focus: usize,
    columns: usize,
    zoom: f32,
    loading: bool,
    installing: Option<String>,
    install_blockers: HashMap<String, String>,
    error: Option<String>,
    filters_open: bool,
    filters_focus: usize,
    profiles_open: bool,
    profile_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    overwrite: raesir_backend::mods::OverwriteSummary,
    overwrite_open: bool,
    overwrite_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    conflicts: raesir_backend::mods::ConflictReport,
    script_extender: Option<(raesir_backend::mods::DetectedExtender, bool)>,
    plugins: Vec<raesir_backend::mods::PluginEntry>,
    hovered_card: Option<String>,
    thumbnails: thumbnails::Thumbnails,
    card_tilt: CardTilt,
    cleanup_registered: bool,
    details: Option<Entity<crate::details::DetailsPage>>,
    dialog: Option<profile_ui::Dialog>,
    profile_name: Entity<EditableTextState>,
    nexus_url: Entity<EditableTextState>,
    nexus_folder: Entity<EditableTextState>,
    nexus_archive: Option<std::path::PathBuf>,
}

impl Launcher {
    pub(crate) fn open_mods(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.games.iter().find(|g| g.source.key == key) else {
            return;
        };
        let game = game.source.clone();
        if !raesir_backend::mods::can_browse_mods(&game) {
            return;
        }
        if raesir_backend::mods::has_managed_nexus(&game) {
            self.check_nexus_account(cx);
        }
        let backend = self.backend.clone();
        let owner = cx.weak_entity();
        let zoom = self.zoom;
        let page = cx.new(|cx| {
            let search = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
            let subscription = cx.subscribe(
                &search,
                |this: &mut ModBrowser, search, _: &TextChanged, cx| {
                    let query = search.read(cx).as_str().trim().to_lowercase();
                    if this.query != query {
                        this.query = query;
                        if this.filter == 1
                            || this.filter == 3
                            || !raesir_backend::mods::can_discover_mods(&this.game)
                        {
                            this.filter_rows(cx);
                        } else {
                            let same_discovery = this.query == this.discovery.query;
                            this.load_discovery(None, false, true, cx);
                            if same_discovery {
                                this.filter_rows(cx);
                            }
                        }
                    } else {
                        cx.notify();
                    }
                },
            );
            let search_focus = search.focus_handle(cx);
            let focus_subscriptions = [
                cx.on_focus(&search_focus, window, |_, _, cx| cx.notify()),
                cx.on_blur(&search_focus, window, |_, _, cx| cx.notify()),
            ];
            ModBrowser {
                owner,
                backend,
                game,
                discovery: Default::default(),
                nexus_revision: 0,
                order: CatalogOrder::All,
                source_filter: None,
                catalog_task: None,
                snapshot: None,
                modde_profile: None,
                workshop_installed: HashSet::new(),
                search,
                _search_changed: subscription,
                _search_focus_subscriptions: focus_subscriptions,
                search_size: SearchSize::Full,
                query: String::new(),
                filter: 0,
                kind_filter: ModKindFilter::default(),
                all_rows: Vec::new(),
                rows: Vec::new(),
                scroll: UniformListScrollHandle::new(),
                pad_focus: None,
                pad_search_open: false,
                profile_focus: 0,
                columns: 4,
                zoom,
                loading: false,
                installing: None,
                install_blockers: HashMap::new(),
                error: None,
                filters_open: false,
                filters_focus: 0,
                profiles_open: false,
                profile_bounds: Default::default(),
                overwrite: Default::default(),
                overwrite_open: false,
                overwrite_bounds: Default::default(),
                conflicts: Default::default(),
                script_extender: None,
                plugins: Vec::new(),
                hovered_card: None,
                thumbnails: Default::default(),
                card_tilt: CardTilt::default(),
                cleanup_registered: false,
                details: None,
                dialog: None,
                profile_name: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
                nexus_url: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
                nexus_folder: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
                nexus_archive: None,
            }
        });
        let focus_search = !self.console_mode && !self.desktop_pad.visible;
        page.update(cx, |page, cx| {
            page.load(false, cx);
            if focus_search {
                page.focus_search(window, cx);
            } else {
                page.pad_focus = Some(0);
            }
        });
        self.mods = Some(page);
        self.menu = false;
        self.close_downloads(cx);
        self.game_menu = None;
        cx.notify();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ModPadOutcome {
    Handled,
    Close,
    LaunchModded(String),
    OpenOsk(crate::console::osk::OskTarget),
}

impl ModBrowser {
    pub(crate) fn game(&self) -> &LibraryGame {
        &self.game
    }

    pub(crate) fn clear_pad_focus(&mut self) {
        self.pad_focus = None;
        self.card_tilt.clear();
    }

    pub(crate) fn set_search_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.emplace(text, cx));
    }

    pub(crate) fn set_profile_name(&mut self, text: &str, cx: &mut Context<Self>) {
        self.profile_name.update(cx, |s, cx| s.emplace(text, cx));
        cx.notify();
    }

    pub(crate) fn current_query(&self, cx: &App) -> String {
        self.search.read(cx).as_str().to_owned()
    }

    pub(crate) fn current_profile_name(&self, cx: &App) -> String {
        self.profile_name.read(cx).as_str().to_owned()
    }

    pub(crate) fn close_pad_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pad_search_open = false;
        if let Some(owner) = self.owner.upgrade() {
            let focus = owner.read(cx).focus.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn on_pad(
        &mut self,
        pad: crate::gamepad::Pad,
        console_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ModPadOutcome {
        use crate::gamepad::Pad;
        if let Some(details) = self.details.clone() {
            let outcome = details.update(cx, |page, cx| page.on_pad(pad, window, cx));
            if matches!(outcome, crate::details::DetailsPadOutcome::Close) {
                self.close_mod_details(window, cx);
            }
            return ModPadOutcome::Handled;
        }
        if self.pad_search_open && pad == Pad::B {
            self.set_search_query("", cx);
            self.close_pad_search(window, cx);
            return ModPadOutcome::Handled;
        }
        if self.dialog.is_some() {
            match pad {
                Pad::B => {
                    self.dismiss_overlay(window, cx);
                }
                Pad::Y
                    if matches!(
                        self.dialog,
                        Some(profile_ui::Dialog::Create | profile_ui::Dialog::Rename { .. })
                    ) =>
                {
                    return ModPadOutcome::OpenOsk(crate::console::osk::OskTarget::ModProfileName);
                }
                Pad::A => {
                    self.submit_dialog(cx);
                }
                _ => {}
            }
            return ModPadOutcome::Handled;
        }
        if self.filters_open {
            let count = self.mods_filter_items().len().max(1);
            match pad {
                Pad::Left | Pad::Up => {
                    self.filters_focus = (self.filters_focus + count - 1) % count;
                    cx.notify();
                }
                Pad::Right | Pad::Down => {
                    self.filters_focus = (self.filters_focus + 1) % count;
                    cx.notify();
                }
                Pad::A => {
                    self.activate_mods_filter_item(self.filters_focus, cx);
                }
                Pad::B | Pad::X => {
                    self.filters_open = false;
                    cx.notify();
                }
                _ => {}
            }
            return ModPadOutcome::Handled;
        }
        if self.profiles_open {
            let count = self
                .snapshot
                .as_ref()
                .map_or(0, |s| s.profiles.len());
            match pad {
                Pad::Up if count > 0 => {
                    self.profile_focus = (self.profile_focus + count - 1) % count;
                    cx.notify();
                }
                Pad::Down if count > 0 => {
                    self.profile_focus = (self.profile_focus + 1) % count;
                    cx.notify();
                }
                Pad::A => {
                    if let Some(id) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.profiles.get(self.profile_focus))
                        .map(|p| p.id.clone())
                    {
                        self.choose_profile(id, cx);
                    }
                }
                Pad::X => {
                    self.open_profile_dialog(profile_ui::Dialog::Create, window, cx);
                    return ModPadOutcome::OpenOsk(crate::console::osk::OskTarget::ModProfileName);
                }
                Pad::B | Pad::Start => {
                    self.profiles_open = false;
                    cx.notify();
                }
                _ => {}
            }
            return ModPadOutcome::Handled;
        }

        let total = self.rows.len();
        let cols = self.columns.max(1);
        let cur = self.pad_focus.unwrap_or(0).min(total.saturating_sub(1));
        match pad {
            Pad::Up | Pad::Down | Pad::Left | Pad::Right => {
                if total == 0 {
                    return ModPadOutcome::Handled;
                }
                let next = match pad {
                    Pad::Left => cur.saturating_sub(1),
                    Pad::Right => (cur + 1).min(total - 1),
                    Pad::Up => cur.saturating_sub(cols),
                    Pad::Down => (cur + cols).min(total - 1),
                    _ => cur,
                };
                self.pad_focus = Some(next);
                self.scroll.scroll_to_item(next / cols, ScrollStrategy::Nearest);
                self.card_tilt
                    .hover_at(next as u64, 0., -0.2, window, cx, |this| {
                        &mut this.card_tilt
                    });
                cx.notify();
            }
            Pad::ScrollUp if total > 0 => {
                let next = cur.saturating_sub(cols);
                self.pad_focus = Some(next);
                self.scroll.scroll_to_item(next / cols, ScrollStrategy::Nearest);
                self.card_tilt
                    .hover_at(next as u64, 0., -0.2, window, cx, |this| {
                        &mut this.card_tilt
                    });
                cx.notify();
            }
            Pad::ScrollDown if total > 0 => {
                let next = (cur + cols).min(total - 1);
                self.pad_focus = Some(next);
                self.scroll.scroll_to_item(next / cols, ScrollStrategy::Nearest);
                self.card_tilt
                    .hover_at(next as u64, 0., -0.2, window, cx, |this| {
                        &mut this.card_tilt
                    });
                cx.notify();
            }
            Pad::A => {
                if let Some(&row_idx) = self.rows.get(cur)
                    && let Some(row) = self.all_rows.get(row_idx)
                {
                    let id = row.id.clone();
                    self.open_mod(&id, window, cx);
                }
            }
            Pad::X => {
                if console_mode {
                    self.filters_open = !self.filters_open;
                    self.filters_focus = 0;
                    cx.notify();
                } else if let Some(&row_idx) = self.rows.get(cur)
                    && let Some(row) = self.all_rows.get(row_idx)
                {
                    let id = row.id.clone();
                    let installed = row.installed;
                    if self.mod_action(&id, installed, cx).is_ok()
                        && self.installing.as_deref() != Some(&id)
                    {
                        self.request_mod_change(id, installed, window, cx);
                    }
                }
            }
            Pad::Y => {
                self.pad_search_open = true;
                cx.notify();
                return ModPadOutcome::OpenOsk(crate::console::osk::OskTarget::ModSearch);
            }
            Pad::LB | Pad::RB => {
                if self.shows_installation_filter() {
                    let delta: isize = if pad == Pad::LB { -1 } else { 1 };
                    let was_installed = self.filter == 1;
                    self.filter = ((self.filter as isize + delta).rem_euclid(3)) as u8;
                    self.pad_focus = Some(0);
                    if self.filter == 1 {
                        self.catalog_task = None;
                    } else if was_installed {
                        self.load_discovery(None, false, false, cx);
                    }
                    self.filter_rows(cx);
                }
            }
            Pad::LT | Pad::RT => {
                let online = raesir_backend::mods::can_discover_mods(&self.game);
                let orders: Vec<CatalogOrder> = if online {
                    vec![
                        CatalogOrder::All,
                        CatalogOrder::Trending,
                        CatalogOrder::Downloads,
                    ]
                } else {
                    vec![CatalogOrder::All, CatalogOrder::Downloads]
                };
                let idx = orders.iter().position(|&o| o == self.order).unwrap_or(0) as isize;
                let delta = if pad == Pad::LT { -1 } else { 1 };
                self.order = orders[(idx + delta).rem_euclid(orders.len() as isize) as usize];
                self.rebuild_rows(cx);
                if self.filter != 1 {
                    self.load_discovery(None, false, false, cx);
                }
            }
            Pad::Start => {
                if self.manages_profiles() {
                    self.profiles_open = !self.profiles_open;
                    self.profile_focus = 0;
                    cx.notify();
                } else {
                    self.kind_filter = match self.kind_filter {
                        ModKindFilter::All => ModKindFilter::Mods,
                        ModKindFilter::Mods => ModKindFilter::Dependencies,
                        ModKindFilter::Dependencies => ModKindFilter::All,
                    };
                    self.filter_rows(cx);
                }
            }
            Pad::Select => {
                return ModPadOutcome::LaunchModded(self.game.key.clone());
            }
            Pad::B => {
                return ModPadOutcome::Close;
            }
            _ => {}
        }
        ModPadOutcome::Handled
    }

    pub(crate) fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let had_dialog = self.dialog.take().is_some();
        if had_dialog {
            self.error = None;
        }
        let dismissed = had_dialog
            || std::mem::replace(&mut self.profiles_open, false)
            || std::mem::replace(&mut self.overwrite_open, false)
            || self.details.take().is_some();
        if dismissed {
            self.restore_focus(window, cx);
            cx.notify();
        }
        dismissed
    }
    pub(crate) fn close_mod_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.details = None;
        self.focus_search(window, cx);
        cx.notify();
    }
    pub(crate) fn mod_status(&self, id: &str) -> (bool, bool, Option<String>) {
        (
            self.all_rows
                .iter()
                .find(|r| r.id == id)
                .is_some_and(|r| r.installed),
            self.installing.is_some(),
            self.error.clone(),
        )
    }
    pub(crate) fn mod_poster(&self, id: &str) -> Option<Arc<RenderImage>> {
        self.all_rows
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| self.thumbnails.cache.peek(r.artwork_key()))
            .map(|r| r.poster.unwrap_or(r.card))
    }

    pub(crate) fn mod_card(
        &self,
        id: &str,
        shape: crate::artwork::CardShape,
    ) -> Option<Arc<RenderImage>> {
        let browser_shape = if self.landscape_cards() {
            crate::artwork::CardShape::Landscape
        } else {
            crate::artwork::CardShape::Portrait
        };
        if browser_shape != shape {
            return None;
        }
        self.all_rows
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| self.thumbnails.cache.peek(r.artwork_key()))
            .map(|r| r.card)
    }

    pub(crate) fn mod_icon_url(&self, id: &str) -> Option<String> {
        self.all_rows
            .iter()
            .find(|r| r.id == id && !r.icon.is_empty())
            .map(|r| r.icon.clone())
    }

    pub(crate) fn mod_installing(&self, id: &str) -> bool {
        self.installing.as_deref() == Some(id)
    }

    pub(crate) fn nexus_domain(&self) -> Option<String> {
        self.discovery.nexus().map(|s| s.community.clone())
    }

    pub(crate) fn mod_version(&self, id: &str) -> Option<String> {
        self.all_rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.version.clone())
    }

    pub(crate) fn resolve_related_mod(&self, id: &str) -> Option<(String, bool)> {
        let canonical = id
            .strip_prefix("hexium:")
            .filter(|rest| !rest.contains(':'));
        let mut exact = None;
        let mut fallback = None;
        let mut installed = false;
        for row in &self.all_rows {
            if row.id == id {
                exact = Some(row.id.clone());
                installed |= row.installed;
            } else if canonical.is_some_and(|c| row.id == c) {
                fallback = Some(row.id.clone());
                installed |= row.installed;
            }
        }
        if let Some(wid) = id
            .strip_prefix("workshop:")
            .and_then(|rest| rest.parse::<u64>().ok())
        {
            installed |= self.workshop_installed.contains(&wid);
        }
        exact
            .or(fallback)
            .map(|open_id| (open_id, installed))
            .or_else(|| installed.then(|| (id.to_owned(), true)))
    }

    pub(crate) fn mod_action(
        &self,
        id: &str,
        installed: bool,
        cx: &App,
    ) -> Result<ModAction, &str> {
        if self.installing.is_some() {
            return Err("A mod operation is in progress.");
        }
        if self.loading {
            return Err("Mod profiles are loading.");
        }
        if installed {
            if id.starts_with("workshop:") {
                raesir_backend::mods::check_workshop_management(&self.game)?;
            }
            return Ok(ModAction::Uninstall);
        }
        self.check_mod_install(id)?;
        if !id.starts_with("nexus:") || self.nexus_signed_in(cx) {
            Ok(ModAction::Install)
        } else if raesir_backend::mods::nexus_account::configured() {
            Ok(ModAction::SignIn)
        } else {
            Ok(ModAction::Import)
        }
    }

    fn check_mod_install(&self, id: &str) -> Result<(), &str> {
        use raesir_backend::mods;

        if let Some(reason) = self.install_blockers.get(id) {
            return Err(reason);
        }
        let unsupported = "Raesir can't install mods from this source for this edition.";
        match id.split_once(':') {
            Some(("gamebanana", _)) => mods::check_gamebanana_install(&self.game),
            Some(("workshop", _)) => mods::check_workshop_management(&self.game),
            Some(("raesir" | "recipe", _)) => Ok(()),
            Some(("nexus" | "modworkshop", _)) if mods::has_managed_nexus(&self.game) => Ok(()),
            Some(("nexus", _)) => {
                mods::check_modde_install(&self.game)?;
                self.can_install_nexus()
                    .then_some(())
                    .ok_or("Raesir can't install Nexus mods for this edition.")
            }
            Some(("hexium", rest)) if !rest.contains(':') => {
                self.manages_profiles().then_some(()).ok_or(unsupported)
            }
            Some(("hexium" | "local" | "modworkshop", _)) => mods::check_modde_install(&self.game),
            _ => mods::community(&self.game).map(|_| ()).ok_or(unsupported),
        }
    }

    pub(crate) fn block_install(&mut self, id: String, reason: String, cx: &mut Context<Self>) {
        self.install_blockers.insert(id, reason);
        if self.filter == 2 {
            self.filter_rows(cx);
        } else {
            cx.notify();
        }
    }

    fn can_install_modde(&self) -> bool {
        self.modde_profile.is_some() || raesir_backend::mods::can_install_modde(&self.game)
    }

    fn uses_modde(&self, id: &str) -> bool {
        if !self.can_install_modde() {
            return false;
        }
        if id.starts_with("local:") {
            return true;
        }
        if id.starts_with("nexus:") {
            return !raesir_backend::mods::has_managed_nexus(&self.game);
        }
        if id.starts_with("gamebanana:") {
            return !raesir_backend::mods::can_install_gamebanana(&self.game);
        }
        if id.starts_with("modworkshop:") {
            return !raesir_backend::mods::has_managed_nexus(&self.game);
        }
        if let Some(rest) = id.strip_prefix("hexium:") {
            return rest.contains(':');
        }
        false
    }

    fn nexus_signed_in(&self, cx: &App) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).nexus_account.signed_in())
    }
    pub(crate) fn request_mod_change(
        &mut self,
        id: String,
        installed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mod_action(&id, installed, cx).is_err() {
            return;
        }
        if installed {
            let dependencies = if id.starts_with("workshop:") {
                Vec::new()
            } else {
                let plan = self
                    .installed_profile(&id)
                    .ok_or_else(|| "Select a mod profile first".to_owned())
                    .and_then(|p| p.removal_plan(&id));
                match plan {
                    Ok(removed) => removed
                        .into_iter()
                        .skip(1)
                        .map(|m| m.name.replace('_', " "))
                        .collect(),
                    Err(error) => {
                        self.error = Some(error);
                        cx.notify();
                        return;
                    }
                }
            };
            let name = self
                .all_rows
                .iter()
                .find(|r| r.id == id)
                .map_or_else(|| id.clone(), |r| r.title.clone());
            self.dialog = Some(profile_ui::Dialog::Uninstall {
                id,
                name,
                dependencies,
            });
            self.error = None;
            cx.notify();
        } else if id.starts_with("nexus:") {
            if self.nexus_signed_in(cx) {
                self.perform_nexus_install(id, None, cx);
            } else if raesir_backend::mods::nexus_account::configured() {
                self.owner
                    .update(cx, |owner, cx| owner.sign_in_nexus(cx))
                    .ok();
            } else {
                let page = self
                    .all_rows
                    .iter()
                    .find(|row| row.id == id)
                    .and_then(|row| row.page.clone());
                self.open_nexus_import(page, window, cx);
            }
        } else if id.starts_with("modworkshop:") || id.starts_with("gamebanana:") {
            self.choose_provider_file(id, cx);
        } else {
            self.change_mod(id, false, cx);
        }
    }

    pub(crate) fn open_mod(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.all_rows.iter().find(|row| row.id == id).cloned() else {
            return;
        };
        self.open_mod_row(row, window, cx);
    }

    pub(crate) fn open_related_mod(
        &mut self,
        id: &str,
        name: &str,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((open_id, _)) = self.resolve_related_mod(id)
            && let Some(row) = self.all_rows.iter().find(|r| r.id == open_id).cloned()
        {
            self.open_mod_row(row, window, cx);
            return;
        }
        let row = Row {
            id: id.to_owned(),
            title: if name.is_empty() {
                id.replace('_', " ")
            } else {
                name.to_owned()
            },
            owner: String::new(),
            description: String::new(),
            version: String::new(),
            available_version: String::new(),
            page: url,
            installed: false,
            enabled: true,
            dependency: false,
            search: String::new(),
            remote: true,
            local_tail: false,
            icon: String::new(),
            source: related_mod_source(id).into(),
        };
        self.open_mod_row(row, window, cx);
    }

    fn open_mod_row(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let domain = row
            .id
            .starts_with("nexus:")
            .then(|| self.discovery.nexus().map(|s| s.community.clone()))
            .flatten();
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let return_focus = owner.read(cx).focus.clone();
        window.focus(&return_focus, cx);
        let mut source =
            raesir_backend::catalog::entry("thunderstore", &row.id, &row.title, vec![], "mods");
        source.client = row.source;
        let data = raesir_backend::details::Details {
            key: source.key.clone(),
            title: row.title,
            description: row.description,
            developers: (!row.owner.is_empty())
                .then_some(row.owner)
                .into_iter()
                .collect(),
            store_url: row.page,
            ..Default::default()
        };
        let poster = self.mod_poster(&row.id);
        let backend = self.backend.clone();
        let owner = self.owner.clone();
        let context = crate::details::ModContext {
            browser: cx.weak_entity(),
            id: row.id.clone(),
            version: row.version,
        };
        let page = cx.new(|cx| {
            crate::details::DetailsPage::for_mod(
                source,
                data,
                poster,
                backend,
                owner,
                return_focus,
                context,
                cx,
            )
        });
        let details_available = match row.id.split_once(':') {
            Some(("deadlock-local" | "local", _)) => false,
            Some(("nexus", _)) => domain.is_some(),
            _ => true,
        };
        if details_available {
            page.update(cx, |page, cx| {
                page.load_mod(self.game.clone(), row.id, domain, cx)
            });
        }
        self.details = Some(page);
        self.profiles_open = false;
        cx.notify();
    }

    pub(crate) fn has_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.focus_handle(cx).is_focused(window)
            || self.profile_name.focus_handle(cx).is_focused(window)
            || self.nexus_url.focus_handle(cx).is_focused(window)
            || self.nexus_folder.focus_handle(cx).is_focused(window)
    }

    pub(crate) fn focus_search_from_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dialog.is_some()
            || self.details.is_some()
            || self.has_text_input_focused(window, cx)
        {
            return false;
        }
        self.profiles_open = false;
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
        true
    }

    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        if self.details.take().is_some() {
            cx.notify();
        }
        window.focus(&self.search.focus_handle(cx), cx);
    }

    fn load(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if refresh {
            self.install_blockers.clear();
        }
        self.load_discovery(None, refresh, false, cx);
        self.refresh_mod_management(cx);
        if self.game.store == "steam" || raesir_backend::mods::can_install_modde(&self.game) {
            let backend = self.backend.clone();
            let game = self.game.clone();
            cx.spawn(async move |this, cx| {
                let (modde, workshop) = cx
                    .background_executor()
                    .spawn(async move {
                        (
                            backend.modde_profile(&game).ok().flatten(),
                            backend.workshop_installed(&game),
                        )
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.modde_profile = modde;
                    this.workshop_installed = workshop.into_iter().collect();
                    this.rebuild_rows(cx);
                })
                .ok();
            })
            .detach();
        }
        if !self.manages_profiles() {
            return;
        }
        self.loading = true;
        self.error = None;
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.mod_catalog(&game, refresh) })
                .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(snapshot) => this.snapshot = Some(snapshot),
                    Err(e) => this.error = Some(e),
                }
                this.rebuild_rows(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn manages_profiles(&self) -> bool {
        self.game.mods.is_some()
    }

    fn can_install_nexus(&self) -> bool {
        raesir_backend::mods::has_managed_nexus(&self.game)
            || self
                .discovery
                .nexus()
                .is_some_and(|s| !s.selected.is_empty())
    }

    fn nexus_url(&self) -> Option<&String> {
        self.discovery
            .nexus()
            .and_then(|s| s.nexus_url.as_ref())
            .or_else(|| self.snapshot.as_ref().and_then(|s| s.nexus_url.as_ref()))
    }

    fn installed_profile(&self, id: &str) -> Option<&Profile> {
        if self.uses_modde(id) {
            return self.modde_profile.as_ref().or_else(|| {
                self.discovery
                    .nexus()
                    .and_then(|s| s.profiles.iter().find(|p| p.id == s.selected))
            });
        }
        let snapshot =
            if id.starts_with("nexus:") && !raesir_backend::mods::has_managed_nexus(&self.game) {
                self.discovery.nexus()
            } else {
                self.snapshot.as_ref()
            }?;
        snapshot.profiles.iter().find(|p| p.id == snapshot.selected)
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.snapshot = Some(snapshot);
        self.rebuild_rows(cx);
    }

    pub(super) fn apply_modde_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        if let Some(Some(snapshot)) = self.discovery.nexus.as_mut()
            && snapshot.selected == "modde"
        {
            snapshot.profiles = vec![profile.clone()];
        }
        self.modde_profile = Some(profile);
        self.rebuild_rows(cx);
        self.refresh_mod_management(cx);
    }

    fn apply_nexus_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if raesir_backend::mods::has_managed_nexus(&self.game) {
            self.apply_snapshot(snapshot, cx);
        } else {
            if snapshot.selected == "modde"
                && let Some(profile) = snapshot.profiles.iter().find(|p| p.id == "modde").cloned()
            {
                self.modde_profile = Some(profile);
            }
            self.nexus_revision += 1;
            self.discovery.nexus = Some(Some(snapshot));
            self.rebuild_rows(cx);
        }
    }

    pub(crate) fn refresh_after_updates(&mut self, cx: &mut Context<Self>) {
        if !self.manages_profiles()
            || self.loading
            || self.installing.is_some()
            || self.dialog.is_some()
        {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        let selected = self.snapshot.as_ref().map(|s| s.selected.clone());
        cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(async move { backend.mod_catalog(&game, false) })
                .await;
            this.update(cx, |this, cx| {
                if this.loading
                    || this.installing.is_some()
                    || this.dialog.is_some()
                    || this.snapshot.as_ref().map(|s| s.selected.clone()) != selected
                {
                    return;
                }
                if let Ok(snapshot) = snapshot {
                    let top = this.scroll.0.borrow().base_handle.offset();
                    this.snapshot = Some(snapshot);
                    this.rebuild_rows(cx);
                    let mut scroll = this.scroll.0.borrow_mut();
                    scroll.deferred_scroll_to_item = None;
                    scroll.base_handle.set_offset(top);
                }
            })
            .ok();
        })
        .detach();
    }

    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let direct_nexus = !raesir_backend::mods::has_managed_nexus(&self.game);
        let modde_installed = self.modde_profile.as_ref().or_else(|| {
            direct_nexus
                .then(|| {
                    self.discovery
                        .nexus()
                        .and_then(|s| s.profiles.iter().find(|p| p.id == s.selected))
                })
                .flatten()
        });
        let installed = [self.installed_profile(""), modde_installed]
            .into_iter()
            .flatten()
            .flat_map(|profile| &profile.installed)
            .collect::<Vec<_>>();
        let installed_map = installed
            .iter()
            .map(|m| {
                let id = if m.hexium && !m.id.starts_with("hexium:") {
                    format!("hexium:{}", m.id)
                } else {
                    m.id.clone()
                };
                (id, (m.version.as_str(), m.automatic, m.enabled))
            })
            .collect::<HashMap<_, _>>();
        let mut local = self
            .snapshot
            .iter()
            .flat_map(|s| s.packages.iter())
            .collect::<Vec<_>>();
        if self.order == CatalogOrder::Downloads {
            local.sort_by_key(|package| std::cmp::Reverse(package.downloads));
        }
        let mut local = local.into_iter();
        let remote = &self.discovery.packages;
        let has_remote = !remote.is_empty();
        let catalog = remote
            .iter()
            .flat_map(|package| {
                [(package, true, false)]
                    .into_iter()
                    .chain(local.next().map(|package| (package, false, false)))
            })
            .collect::<Vec<_>>();
        let remote_ids = remote
            .iter()
            .map(|package| package.id.as_str())
            .collect::<HashSet<_>>();
        let mut listed = HashSet::new();
        let mut rows = catalog
            .into_iter()
            .chain(local.map(|package| (package, false, has_remote)))
            .filter(|(package, remote, _)| {
                (*remote || !remote_ids.contains(package.id.as_str()))
                    && listed.insert(package.id.as_str())
            })
            .map(|(p, remote, local_tail)| {
                let installed_entry = installed_map.get(p.id.as_str()).copied();
                let workshop_sub = p
                    .id
                    .strip_prefix("workshop:")
                    .and_then(|id| id.parse::<u64>().ok())
                    .is_some_and(|wid| self.workshop_installed.contains(&wid));
                Row {
                    search: String::new(),
                    remote,
                    local_tail,
                    icon: p.icon.clone(),
                    id: p.id.clone(),
                    title: p.name.replace('_', " "),
                    owner: p.owner.clone(),
                    description: p.description.clone(),
                    version: installed_entry
                        .map_or(p.version.as_str(), |(version, _, _)| version)
                        .to_owned(),
                    available_version: p.version.clone(),
                    page: Some(p.page.clone()).filter(|page| !page.is_empty()),
                    installed: installed_entry.is_some() || workshop_sub,
                    enabled: installed_entry.map_or(true, |(_, _, enabled)| enabled),
                    dependency: installed_entry.is_some_and(|(_, automatic, _)| automatic),
                    source: p.source.clone(),
                }
            })
            .collect::<Vec<_>>();
        let community = self.snapshot.as_ref().map_or("", |s| s.community.as_str());
        rows.extend(installed.into_iter().filter_map(|m| {
            let row_id = if m.hexium && !m.id.starts_with("hexium:") {
                format!("hexium:{}", m.id)
            } else {
                m.id.clone()
            };
            if listed.contains(row_id.as_str()) {
                return None;
            }
            let (source, page) = if let Some(id) = m.id.strip_prefix("nexus:") {
                (
                    "Nexus Mods",
                    self.nexus_url().map(|url| format!("{url}{id}")),
                )
            } else if let Some(id) = m.id.strip_prefix("modworkshop:") {
                (
                    "ModWorkshop",
                    Some(format!("https://modworkshop.net/mod/{id}")),
                )
            } else if let Some((kind, id)) = m
                .id
                .strip_prefix("gamebanana:")
                .and_then(|id| id.split_once(':'))
            {
                (
                    "GameBanana",
                    Some(format!("https://gamebanana.com/{kind}/{id}")),
                )
            } else if m.id.starts_with("raesir:") || m.id.starts_with("recipe:") {
                ("Raesir", None)
            } else if m.local {
                ("Local", None)
            } else if let Some(rest) = m.id.strip_prefix("hexium:") {
                let (slug, pkg) = rest
                    .split_once(':')
                    .map_or((community, rest), |(s, p)| (s, p));
                (
                    "Hexium",
                    pkg.split_once('-').map(|(owner, name)| {
                        format!("https://{slug}.hexium.gg/mods/{owner}/{name}")
                    }),
                )
            } else if m.hexium {
                (
                    "Hexium",
                    m.id.split_once('-').map(|(owner, name)| {
                        format!("https://{community}.hexium.gg/mods/{owner}/{name}")
                    }),
                )
            } else {
                (
                    "Thunderstore",
                    Some(format!(
                        "https://thunderstore.io/c/{community}/p/{}/",
                        m.id.replace('-', "/")
                    )),
                )
            };
            Some(Row {
                search: String::new(),
                remote: false,
                local_tail: false,
                icon: String::new(),
                id: row_id,
                title: m.name.replace('_', " "),
                owner: m.owner.clone(),
                description: if m.local {
                    "Local mod"
                } else {
                    "Installed mod"
                }
                .into(),
                version: m.version.clone(),
                available_version: m.version.clone(),
                page,
                installed: true,
                enabled: m.enabled,
                dependency: m.automatic,
                source: source.into(),
            })
        }));
        let mut extra_workshop: Vec<u64> = self
            .workshop_installed
            .iter()
            .copied()
            .filter(|wid| !listed.contains(format!("workshop:{wid}").as_str()))
            .collect();
        extra_workshop.sort_unstable();
        for wid in extra_workshop {
            let id = format!("workshop:{wid}");
            rows.push(Row {
                search: String::new(),
                remote: false,
                local_tail: false,
                icon: String::new(),
                id,
                title: format!("Workshop item {wid}"),
                owner: String::new(),
                description: "Subscribed Steam Workshop item".into(),
                version: String::new(),
                available_version: String::new(),
                page: Some(format!(
                    "https://steamcommunity.com/sharedfiles/filedetails/?id={wid}"
                )),
                installed: true,
                enabled: true,
                dependency: false,
                source: "Steam Workshop".into(),
            });
        }
        for row in &mut rows {
            row.search = format!("{} {} {} {}", row.id, row.title, row.description, row.owner)
                .to_lowercase();
        }
        self.all_rows = rows;
        self.filter_rows(cx);
    }

    fn filter_rows(&mut self, cx: &mut Context<Self>) {
        // Defer un-interleaved local packages while more remote pages exist so
        // loading the next remote page appends cleanly instead of inserting
        // between already-visible local rows.
        let defer_local_tail = self.source_filter.is_none()
            && self.filter == 0
            && self.kind_filter != ModKindFilter::Dependencies
            && self.query.is_empty()
            && !self.discovery.packages.is_empty()
            && self.discovery.has_more();
        let matched = self
            .all_rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                self.source_filter.is_none_or(|source| r.source == source)
                    && (self.filter == 0
                        || self.filter == 1 && r.installed
                        || self.filter == 2
                            && !r.installed
                            && self.check_mod_install(&r.id).is_ok())
                    && (r.remote && self.filter != 1 && self.discovery.query == self.query
                        || self.query.is_empty()
                        || r.search.contains(&self.query))
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let deduped = if self.source_filter.is_none() {
            dedupe_indices(&self.all_rows, matched, defer_local_tail)
        } else {
            matched
        };
        let mut visible = filter_by_kind(&self.all_rows, deduped, self.kind_filter);
        if self.filter == 1
            && let Some(profile) = &self.modde_profile
        {
            let order: HashMap<&str, usize> = profile
                .installed
                .iter()
                .enumerate()
                .map(|(idx, m)| (m.id.as_str(), idx))
                .collect();
            visible.sort_by_key(|&idx| {
                order
                    .get(self.all_rows[idx].id.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        self.rows = visible;
        self.card_tilt.clear();
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn choose_profile(&mut self, profile: String, cx: &mut Context<Self>) {
        if self.loading || self.installing.is_some() {
            return;
        }
        self.profiles_open = false;
        self.loading = true;
        let backend = self.backend.clone();
        let game = self.game.clone();
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.choose_mod_profile(&game, &profile)?;
                    let snapshot = backend.mod_catalog(&game, false)?;
                    Ok::<_, String>((snapshot, report))
                })
                .await;
            if let Ok((_, report)) = &result {
                owner
                    .update(cx, |owner, cx| owner.apply_report(report.clone(), cx))
                    .ok();
            }
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok((snapshot, _)) => {
                        this.apply_snapshot(snapshot, cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn change_mod(&mut self, id: String, uninstall: bool, cx: &mut Context<Self>) {
        if self.installing.is_some() || self.loading {
            return;
        }
        let package =
            if !uninstall && (id.starts_with("gamebanana:") || id.starts_with("modworkshop:")) {
                id.rsplit_once(':').map_or(id.as_str(), |(id, _)| id)
            } else {
                &id
            };
        self.installing = Some(package.to_owned());
        self.error = None;
        let backend = self.backend.clone();
        let game = self.game.clone();
        let owner = self.owner.clone();
        if id.starts_with("workshop:") {
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { backend.workshop_change(&game, &id, !uninstall) })
                    .await;
                this.update(cx, |this, cx| {
                    this.installing = None;
                    match result {
                        Ok(ids) => {
                            this.workshop_installed = ids.into_iter().collect();
                            this.rebuild_rows(cx);
                        }
                        Err(e) => this.error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            cx.notify();
            return;
        }
        if self.uses_modde(package) {
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if uninstall {
                            backend.uninstall_modde_mod(&game, &id)
                        } else {
                            backend.install_modde_mod(&game, &id)
                        }
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.installing = None;
                    match result {
                        Ok(profile) => this.apply_modde_profile(profile, cx),
                        Err(e) => this.install_failed(e, cx),
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            cx.notify();
            return;
        }
        let nexus = id.starts_with("nexus:");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if uninstall {
                        backend.uninstall_mod(&game, &id)
                    } else {
                        backend.install_mod(&game, &id)
                    }
                })
                .await;
            if let Ok((_, report)) = &result {
                owner
                    .update(cx, |owner, cx| owner.apply_report(report.clone(), cx))
                    .ok();
            }
            this.update(cx, |this, cx| {
                this.installing = None;
                match result {
                    Ok((snapshot, _)) if nexus => this.apply_nexus_snapshot(snapshot, cx),
                    Ok((snapshot, _)) => this.apply_snapshot(snapshot, cx),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn import_deadlock_archive(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.installing.is_some() {
            return;
        }
        self.loading = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a Deadlock VPK or mod archive".into()),
        });
        let backend = self.backend.clone();
        let game = self.game.clone();
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = match selection.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => cx
                        .background_executor()
                        .spawn(async move { backend.import_deadlock_mod(&game, &path) })
                        .await
                        .map(Some),
                    None => Ok(None),
                },
                Ok(Ok(None)) => Ok(None),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            if let Ok(Some((_, report))) = &result {
                owner
                    .update(cx, |owner, cx| owner.apply_report(report.clone(), cx))
                    .ok();
            }
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(Some((snapshot, _))) => {
                        this.error = None;
                        this.apply_snapshot(snapshot, cx);
                    }
                    Ok(None) => {}
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn landscape_cards(&self) -> bool {
        !self.manages_profiles() || self.snapshot.as_ref().is_some_and(|s| s.uses_smapi())
    }

    fn card_ratio(&self) -> f32 {
        if self.landscape_cards() {
            let (width, height) = crate::artwork::LANDSCAPE_CARD_SIZE;
            height as f32 / width as f32
        } else {
            crate::CARD_POSTER_RATIO
        }
    }

    fn card(&mut self, i: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(i).and_then(|&i| self.all_rows.get(i)) else {
            return div().into_any_element();
        };
        let ready = self.thumbnails.cache.get(row.artwork_key());
        let cover = ready.as_ref().map(|ready| ready.card.clone());
        let title = row.title.clone();
        let installed = row.installed;
        let enabled = row.enabled;
        let busy = self.installing.as_deref() == Some(&row.id);
        let id = row.id.clone();
        let action_id = id.clone();
        let action = self.mod_action(&id, installed, cx);
        let available = action.is_ok();
        let fallback = if installed {
            ModAction::Uninstall
        } else {
            ModAction::Install
        };
        let modde_slot = (self.filter == 1)
            .then(|| {
                self.modde_profile.as_ref().and_then(|profile| {
                    let pos = profile.installed.iter().position(|m| m.id == id)?;
                    Some((pos, profile.installed.len()))
                })
            })
            .flatten();
        let hovered = self.hovered_card.as_deref() == Some(id.as_str());
        let actions = div()
            .flex()
            .items_center()
            .gap(rems(0.25))
            .when_some(
                modde_slot.filter(|_| hovered && !busy && !self.loading),
                |d, (pos, total)| {
                    let up_id = id.clone();
                    let down_id = id.clone();
                    let toggle_id = id.clone();
                    let can_up = pos > 0;
                    let can_down = pos + 1 < total;
                    d.when(total > 1, |d| {
                        d.child(
                            header::button_tooltip(
                                header::item_action(format!("mod-up-{up_id}"), false)
                                    .opacity(if can_up { 1. } else { 0.4 })
                                    .child(icon("collapse").text_color(rgb(0xf0f0f0))),
                                "Move earlier in load order",
                            )
                            .when(can_up, |b| {
                                b.on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.move_installed_mod(up_id.clone(), -1, cx);
                                }))
                            }),
                        )
                        .child(
                            header::button_tooltip(
                                header::item_action(format!("mod-down-{down_id}"), false)
                                    .opacity(if can_down { 1. } else { 0.4 })
                                    .child(icon("expand").text_color(rgb(0xf0f0f0))),
                                "Move later in load order",
                            )
                            .when(can_down, |b| {
                                b.on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.move_installed_mod(down_id.clone(), 1, cx);
                                }))
                            }),
                        )
                    })
                    .child(
                        header::button_tooltip(
                            header::item_action(format!("mod-toggle-{toggle_id}"), false)
                                .child(
                                    icon(if enabled { "check" } else { "close" }).text_color(
                                        if enabled {
                                            rgb(0x9ff4bc)
                                        } else {
                                            rgb(0xb0b0b0)
                                        },
                                    ),
                                ),
                            if enabled { "Disable mod" } else { "Enable mod" },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_installed_mod(toggle_id.clone(), !enabled, cx);
                        })),
                    )
                },
            )
            .child(
                action
                    .unwrap_or(fallback)
                    .button(format!("mod-action-{action_id}"), busy, true, action.err())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if available && !busy {
                            this.request_mod_change(action_id.clone(), installed, window, cx);
                        }
                    })),
            );
        let conflict = (self.filter == 1)
            .then(|| self.conflict_pill(&id, &title, cx))
            .flatten();
        let badges = (row.dependency || conflict.is_some() || (modde_slot.is_some() && !enabled))
            .then(|| {
                div()
                    .absolute()
                    .top(rems(0.5))
                    .left(rems(0.5))
                    .right(rems(0.5))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.3))
                    .when(row.dependency, |d| {
                        d.child(
                            div()
                                .id(format!("mod-dependency-{id}"))
                                .size(rems(1.9))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x101010b3))
                                .child(icon("cogged-wheel-system-symbolic").size(rems(1.25)))
                                .tooltip(|_, cx| {
                                    cx.new(|_| {
                                        crate::header::Tooltip("Installed as a dependency".into())
                                    })
                                    .into()
                                }),
                        )
                    })
                    .when(modde_slot.is_some() && !enabled, |d| {
                        d.child(
                            div()
                                .px(rems(0.5))
                                .py(rems(0.2))
                                .rounded_full()
                                .bg(rgba(0x101010cc))
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .text_color(rgb(0xb0b0b0))
                                .child("Disabled"),
                        )
                    })
                    .when_some(conflict, |d, badge| d.child(badge))
            });
        let ratio = self.card_ratio();
        let dimmed = (!installed && (available || busy)) || (installed && !enabled);
        let total_height = ArtworkCard::height(width, ratio, self.zoom, true);
        let tilt_id = i as u64;
        let tilt = self.card_tilt.sample(tilt_id);
        let warped = match cover.as_deref() {
            Some(poster) => self.card_tilt.warped_titled_cover(
                tilt_id,
                poster,
                width,
                width * ratio,
                total_height,
                self.zoom * 0.8,
                0x141414,
                dimmed,
            ),
            None => self.card_tilt.warped_surface(
                tilt_id,
                width,
                total_height,
                self.zoom * 0.8,
                0x181818,
            ),
        };
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let move_bounds = bounds.clone();
        let drag_id = id.clone();
        let drag_title = title.clone();
        let hover_id = id.clone();
        let pad_focused = self.pad_focus == Some(i);
        ArtworkCard {
            width,
            ratio,
            title,
            cover,
            dimmed,
            show_title: true,
            tilt,
            warped,
        }
        .render(format!("mod-poster-{id}"), badges, Some(actions), self.zoom)
        .id(format!("mod-card-{id}"))
        .when(pad_focused, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(rems(width / self.zoom * 0.18))
                    .right(rems(width / self.zoom * 0.18))
                    .h(px(3.5))
                    .rounded_full()
                    .bg(rgb(crate::theme::ACCENT))
                    .shadow(crate::theme::accent_glow(10.)),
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
            if *hovered {
                if this.hovered_card.as_deref() != Some(hover_id.as_str()) {
                    this.hovered_card = Some(hover_id.clone());
                    cx.notify();
                }
            } else {
                if this.hovered_card.as_deref() == Some(hover_id.as_str()) {
                    this.hovered_card = None;
                    cx.notify();
                }
                this.card_tilt
                    .leave(tilt_id, window, cx, |this| &mut this.card_tilt);
            }
        }))
        .when_some(modde_slot, |d, (slot_index, _)| {
            d.on_drag(
                manage_ui::DraggedMod {
                    id: drag_id,
                    title: drag_title,
                },
                |dragged, _, _, cx| cx.new(|_| manage_ui::DragPreview(dragged.title.clone())),
            )
            .drag_over::<manage_ui::DraggedMod>(|style, _, _, _| {
                style.border_2().border_color(rgb(0x9ff4bc))
            })
            .on_drop::<manage_ui::DraggedMod>(cx.listener(
                move |this, dragged: &manage_ui::DraggedMod, _, cx| {
                    this.reorder_installed_mod(dragged.id.clone(), slot_index, cx);
                },
            ))
        })
        .on_click(cx.listener(move |this, _, window, cx| this.open_mod(&id, window, cx)))
        .into_any_element()
    }

    fn compact_profile_header(&self, viewport: f32) -> bool {
        let threshold = if self.manages_profiles() {
            97.
        } else if self.shows_installation_filter() {
            87.
        } else {
            83.
        };
        viewport / self.zoom < threshold
    }

    fn profile_controls(&self, viewport: f32, cx: &mut Context<Self>) -> Div {
        let profile_bounds = self.profile_bounds.clone();
        let profile_label = self
            .snapshot
            .as_ref()
            .and_then(|s| s.profiles.iter().find(|p| p.id == s.selected))
            .map_or_else(|| "Default".to_owned(), |p| p.name.clone());
        div()
            .flex()
            .flex_none()
            .gap(rems(0.6))
            .child(
                pill()
                    .id("mods-profile")
                    .h(rems(2.9))
                    .px(rems(0.8))
                    .on_prepaint(move |paint, _, _| profile_bounds.set(paint.bounds))
                    .child(
                        div()
                            .max_w(rems(if viewport < 1100. { 6. } else { 10. }))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(profile_label.clone()),
                    )
                    .child(icon("expand"))
                    .cursor_pointer()
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::header::Tooltip(profile_label.clone()))
                            .into()
                    })
                    .when(self.installing.is_none() && !self.loading, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_open = !this.profiles_open;
                            cx.notify();
                        }))
                    }),
            )
            .child(
                pill().h(rems(2.9)).child(
                    button("new-mod-profile", "more", false)
                        .tooltip(|_, cx| {
                            cx.new(|_| crate::header::Tooltip("New profile".into()))
                                .into()
                        })
                        .when(self.installing.is_none() && !self.loading, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.open_profile_dialog(profile_ui::Dialog::Create, window, cx)
                            }))
                        }),
                ),
            )
    }

    fn shows_installation_filter(&self) -> bool {
        self.manages_profiles()
            || self.can_install_nexus()
            || self.can_install_modde()
            || !self.workshop_installed.is_empty()
            || raesir_backend::mods::can_manage_workshop(&self.game)
    }

    fn order_filters(&self, cx: &mut Context<Self>) -> Div {
        let online = raesir_backend::mods::can_discover_mods(&self.game);
        pill().children(
            [
                ("all", "Default order", CatalogOrder::All, true),
                ("trending", "Trending", CatalogOrder::Trending, online),
                ("install", "Most downloaded", CatalogOrder::Downloads, true),
            ]
            .into_iter()
            .enumerate()
            .filter(|(_, (_, _, _, show))| *show)
            .map(|(i, (name, label, order, _))| {
                filter_button(("mod-order", i), name, self.order == order, label).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if this.order == order {
                            return;
                        }
                        this.order = order;
                        this.rebuild_rows(cx);
                        if this.filter != 1 {
                            this.load_discovery(None, false, false, cx);
                        }
                    }),
                )
            }),
        )
    }

    fn installation_filters(&self, cx: &mut Context<Self>) -> Div {
        let bethesda = raesir_backend::mods::is_bethesda_game(&self.game);
        let mut choices: Vec<(&'static str, &'static str, u8)> = vec![
            ("all", "All mods", 0),
            ("installed", "Installed", 1),
            ("not-installed", "Not installed", 2),
        ];
        if bethesda {
            choices.push(("mods", "Plugins", 3));
        }
        pill().children(choices.into_iter().enumerate().map(|(i, (name, label, filter))| {
            filter_button(("mod-filter", i), name, self.filter == filter, label).on_click(
                cx.listener(move |this, _, _, cx| {
                    if this.filter == filter {
                        return;
                    }
                    let was_local_only = this.filter == 1 || this.filter == 3;
                    this.filter = filter;
                    if filter == 1 || filter == 3 {
                        this.catalog_task = None;
                        this.refresh_mod_management(cx);
                    } else if was_local_only {
                        this.load_discovery(None, false, false, cx);
                    }
                    this.filter_rows(cx);
                }),
            )
        }))
    }

    fn kind_filters(&self, cx: &mut Context<Self>) -> Div {
        pill().children(
            [
                ("all", "All", ModKindFilter::All),
                ("mods", "Mods", ModKindFilter::Mods),
                (
                    "cogged-wheel-system-symbolic",
                    "Dependencies",
                    ModKindFilter::Dependencies,
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (name, label, kind))| {
                filter_button(("mod-kind", i), name, self.kind_filter == kind, label).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if this.kind_filter == kind {
                            return;
                        }
                        this.kind_filter = kind;
                        this.filter_rows(cx);
                    }),
                )
            }),
        )
    }

    fn source_filters(&self, cx: &mut Context<Self>) -> Div {
        const SOURCES: [&str; 7] = [
            "Raesir",
            "Nexus Mods",
            "GameBanana",
            "Steam Workshop",
            "Thunderstore",
            "Hexium",
            "ModWorkshop",
        ];
        pill()
            .child(
                filter_button(
                    "all-mod-sources",
                    "all",
                    self.source_filter.is_none(),
                    "All mod sources",
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.source_filter = None;
                    this.filter_rows(cx);
                })),
            )
            .children(SOURCES.into_iter().enumerate().map(|(i, source)| {
                header::button_tooltip(
                    header::button_shell(("mod-source", i), self.source_filter == Some(source)),
                    source,
                )
                .child(crate::icons::mod_source_icon(source))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.source_filter = (this.source_filter != Some(source)).then_some(source);
                    this.filter_rows(cx);
                }))
            }))
    }

    fn header(&self, viewport: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let owner = self.owner.clone();
        let queue_owner = self.owner.clone();
        let (settings_open, settings_bounds, console_mode, pad_family) =
            self.owner.upgrade().map_or(
                (false, None, false, crate::gamepad::GlyphFamily::default()),
                |owner| {
                    let owner = owner.read(cx);
                    (
                        owner.menu,
                        Some(owner.settings_bounds.clone()),
                        owner.console_mode,
                        owner.gamepad_family,
                    )
                },
            );
        let queue = self.owner.upgrade().and_then(|o| {
            let owner = o.read(cx);
            owner
                .download_summary()
                .map(|label| (label, owner.downloads_open, owner.downloads_bounds.clone()))
        });
        let game = self.game.title.clone();
        let heading = format!("{game} · Mods");
        let title_width = (viewport / self.zoom * 0.34).clamp(6., 33.);
        bar()
            .gap(rems(0.6))
            .child(
                div()
                    .flex()
                    .gap(rems(0.6))
                    .min_w_0()
                    .child(
                        header::back_button("mods-back")
                            .min_w_0()
                            .tooltip(move |_, cx| {
                                cx.new(|_| crate::header::Tooltip(heading.clone())).into()
                            })
                            .when(console_mode, |d| {
                                d.child(crate::console::glyphs::glyph_badge(
                                    pad_family,
                                    crate::gamepad::Pad::B,
                                ))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(rems(title_width))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .when(!console_mode && viewport / self.zoom >= 41., |d| {
                                        d.child(format!("{game} ·"))
                                    }),
                            )
                            .child(div().flex_none().whitespace_nowrap().child("Mods"))
                            .on_click(move |_, window, cx| {
                                owner
                                    .update(cx, |owner, cx| {
                                        owner.mods = None;
                                        window.focus(&owner.focus, cx);
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    )
                    .when(
                        self.manages_profiles() && !self.compact_profile_header(viewport),
                        |d| d.child(self.profile_controls(viewport, cx)),
                    )
                    .when(!self.overwrite.is_empty(), |d| {
                        d.child(self.overwrite_pill(cx))
                    }),
            )
            .child({
                if console_mode {
                    let has_mod_filters = self.order != CatalogOrder::All
                        || self.filter != 0
                        || self.kind_filter != ModKindFilter::Mods
                        || self.source_filter.is_some();
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.55))
                        .child(
                            pill()
                                .id("mods-deck-search")
                                .h(rems(header::BAR_HEIGHT))
                                .px(rems(0.75))
                                .gap(rems(0.45))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(crate::theme::BAR_BG_ACTIVE)))
                                .child(icon("search").size(rems(1.2)))
                                .when(!self.query.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .max_w(rems(14.))
                                            .truncate()
                                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                            .child(self.query.clone()),
                                    )
                                })
                                .child(crate::console::glyphs::glyph_badge(
                                    pad_family,
                                    crate::gamepad::Pad::Y,
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pad_search_open = true;
                                    if let Some(owner) = this.owner.upgrade() {
                                        let query = this.current_query(cx);
                                        owner.update(cx, |owner, cx| {
                                            owner.open_osk(
                                                "Search mods",
                                                crate::console::osk::OskTarget::ModSearch,
                                                &query,
                                                cx,
                                            );
                                        });
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            pill()
                                .id("mods-deck-filters")
                                .h(rems(header::BAR_HEIGHT))
                                .px(rems(0.7))
                                .gap(rems(0.45))
                                .cursor_pointer()
                                .when(self.filters_open || has_mod_filters, |d| {
                                    d.bg(rgba(crate::theme::ACCENT_SOFT))
                                        .border_1()
                                        .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                })
                                .hover(|s| s.bg(rgba(crate::theme::BAR_BG_ACTIVE)))
                                .child(icon("filters").size(rems(1.2)).when(has_mod_filters, |i| {
                                    i.text_color(rgb(crate::theme::ACCENT_HI))
                                }))
                                .child(crate::console::glyphs::glyph_badge(
                                    pad_family,
                                    crate::gamepad::Pad::X,
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.filters_open = !this.filters_open;
                                    this.filters_focus = 0;
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                } else {
                    let pad_controls = self.owner.upgrade().and_then(|o| {
                        let owner = o.read(cx);
                        let search_focused = self.search.focus_handle(cx).is_focused(window);
                        (owner.desktop_pad.visible && !self.pad_search_open && !search_focused)
                            .then_some(owner.gamepad_family)
                    });
                    if let Some(family) = pad_controls {
                        use crate::gamepad::Pad;
                        let hints: &[(Pad, &'static str)] = &[
                            (Pad::A, "Details"),
                            (Pad::X, "Install"),
                            (Pad::Y, "Search"),
                            (Pad::B, "Back"),
                        ];
                        crate::console::glyphs::controls_pill(
                            "mods-pad-controls-pill",
                            family,
                            hints,
                            2.9,
                            28.,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pad_search_open = true;
                            this.focus_search(window, cx);
                            cx.notify();
                        }))
                        .into_any_element()
                    } else {
                        header::search_field(
                            "mods-search-pill",
                            "search-mods",
                            &self.search,
                            self.search_size,
                            "Search mods",
                            window,
                            cx,
                        )
                        .on_prepaint(cx.listener(
                            |this, paint: &InteractivityPrepaint, window, cx| {
                                let width = paint.bounds.size.width / window.rem_size();
                                let size = SearchSize::for_width(width);
                                if this.search_size != size {
                                    this.search_size = size;
                                    cx.notify();
                                }
                            },
                        ))
                        .into_any_element()
                    }
                }
            })
            .child(
                div()
                    .flex()
                    .gap(rems(0.6))
                    .flex_none()
                    .when_some(queue, |d, (label, open, bounds)| {
                        d.child(
                            crate::downloads::queue_pill(
                                if viewport / self.zoom < 54. {
                                    String::new()
                                } else {
                                    label
                                },
                                open,
                                bounds,
                            )
                            .on_click(move |_, _, cx| {
                                queue_owner
                                    .update(cx, |owner, cx| owner.toggle_downloads(cx))
                                    .ok();
                            }),
                        )
                    })
                    .when(!console_mode && !self.compact_profile_header(viewport), |d| {
                        d.child(self.order_filters(cx))
                            .when(self.shows_installation_filter(), |d| {
                                d.child(self.installation_filters(cx))
                            })
                            .when(self.manages_profiles(), |d| d.child(self.kind_filters(cx)))
                            .child(self.source_filters(cx))
                    })
                    .child(
                        pill()
                            .child(
                                header::refresh_button(
                                    "refresh-mods",
                                    "Refresh mods",
                                    header::BUTTON_WIDTH,
                                    self.loading,
                                )
                                .when(
                                    !self.loading && self.installing.is_none(),
                                    |d| {
                                        d.on_click(
                                            cx.listener(|this, _, _, cx| this.load(true, cx)),
                                        )
                                    },
                                ),
                            )
                            .child(header::settings_button(
                                self.owner.clone(),
                                header::BUTTON_WIDTH,
                                settings_open,
                                settings_bounds,
                            )),
                    )
                    .when(crate::client_titlebar(window) && !console_mode, |d| {
                        d.child(header::window_controls(
                            self.owner.clone(),
                            header::BUTTON_WIDTH,
                        ))
                    }),
            )
            .into_any_element()
    }
}

impl Render for ModBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.cleanup_registered {
            cx.on_release_in(window, |this, window, _| {
                this.thumbnails.cache.clear(window);
                this.card_tilt.drop_all(window);
            })
            .detach();
            self.cleanup_registered = true;
        }
        if self.details.is_some() || self.dialog.is_some() || self.profiles_open {
            self.card_tilt.clear();
        }
        self.card_tilt.release_textures(window);
        if let Some(page) = self.details.clone() {
            return div()
                .absolute()
                .inset_0()
                .occlude()
                .child(page)
                .when(self.dialog.is_some(), |d| d.child(self.profile_dialog(cx)))
                .into_any_element();
        }
        self.zoom = self
            .owner
            .upgrade()
            .map_or(self.zoom, |owner| owner.read(cx).zoom);
        let viewport = f32::from(window.viewport_size().width);
        let landscape = self.landscape_cards();
        let CardGrid {
            columns,
            width,
            row_height,
        } = CardGrid::new(
            viewport,
            self.zoom,
            if landscape { 22. } else { 15. },
            if landscape { 1 } else { 2 },
            self.card_ratio(),
            true,
        );
        let managed_nexus = raesir_backend::mods::has_managed_nexus(&self.game);
        let add_card = managed_nexus
            && self.filter == 0
            && self.query.is_empty()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.nexus_url.is_some());
        let offset = usize::from(add_card);
        let first_row = {
            let scroll = self.scroll.0.borrow();
            scroll.deferred_scroll_to_item.map_or_else(
                || {
                    ((-f32::from(scroll.base_handle.offset().y) - self.zoom * 1.3) / row_height)
                        .max(0.) as usize
                },
                |request| request.item_index,
            )
        };
        let visible_rows =
            (f32::from(window.viewport_size().height) / row_height).ceil() as usize + 2;
        let (first, after) = if self.rows.is_empty() {
            (0, 0)
        } else {
            (
                (first_row * columns).saturating_sub(offset),
                ((first_row + visible_rows) * columns).saturating_sub(offset),
            )
        };
        self.maintain_thumbnails(first, after, window, cx);
        let this = cx.weak_entity();
        self.columns = columns;
        let row_count = (self.rows.len() + offset).div_ceil(columns);
        let remote_rows = self
            .rows
            .iter()
            .rposition(|&i| self.all_rows[i].remote)
            .map_or(row_count, |last| (last + offset + 1).div_ceil(columns));
        let rows = uniform_list("mods-grid", row_count, move |range, _, cx| {
            this.update(cx, |this, cx| {
                this.load_visible_discovery(range.end, remote_rows, cx);
                range
                    .map(|row| {
                        div()
                            .w_full()
                            .h(px(row_height))
                            .flex()
                            .gap(rems(1.25))
                            .px(rems(1.5))
                            .pb(rems(1.15))
                            .children(
                                (row * columns
                                    ..((row + 1) * columns).min(this.rows.len() + offset))
                                    .map(|i| {
                                        if add_card && i == 0 {
                                            this.install_card(width, cx)
                                        } else {
                                            this.card(i - offset, width, cx)
                                        }
                                    }),
                            )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .track_scroll(&self.scroll)
        .pt(rems(1.3))
        .flex_1()
        .min_h_0()
        .w_full();
        let profile_bounds = self.profile_bounds.get();
        let overwrite_bounds = self.overwrite_bounds.get();
        let console_mode = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).console_mode);
        let compact = !console_mode && self.compact_profile_header(viewport);
        let import_deadlock = raesir_backend::mods::can_install_gamebanana(&self.game);
        let import = ((self.can_install_nexus() && self.nexus_url().is_some())
            || self.can_install_modde())
            && !add_card;
        let script_extender_toggle = (self.filter == 1 || self.filter == 3)
            .then(|| self.script_extender_pill(cx))
            .flatten();
        let warnings = self
            .snapshot
            .iter()
            .flat_map(|s| &s.warnings)
            .chain(&self.discovery.warnings)
            .cloned()
            .collect::<Vec<_>>();
        let workshop_warning = warnings
            .iter()
            .any(|warning| warning.starts_with("Steam Workshop:"));
        let empty = self.rows.is_empty() && !add_card;
        let waiting = empty && (self.loading || self.catalog_task.is_some());
        let has_top_controls = (self.error.is_some() && self.dialog.is_none())
            || import
            || import_deadlock
            || compact
            || script_extender_toggle.is_some()
            || self.snapshot.as_ref().is_some_and(|s| s.uses_smapi())
            || (self.nexus_url().is_some() && self.can_install_nexus())
            || !warnings.is_empty();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x000000))
            .pt(rems(if has_top_controls || self.filter == 3 {
                4.5
            } else {
                3.6
            }))
            .flex()
            .flex_col()
            .gap(rems(0.9))
            .when_some(
                self.error.clone().filter(|_| self.dialog.is_none()),
                |d, error| {
                    d.child(
                        pill()
                            .mx(rems(1.5))
                            .rounded(rems(1.))
                            .px(rems(1.))
                            .py(rems(0.7))
                            .text_color(rgb(0xffc4ab))
                            .child(error),
                    )
                },
            )
            .when(
                import || import_deadlock || compact || script_extender_toggle.is_some(),
                |d| {
                    d.child(
                        div()
                            .mx(rems(1.5))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(rems(0.6))
                            .when(compact && self.manages_profiles(), |d| {
                                d.child(self.profile_controls(viewport, cx))
                            })
                            .when(compact, |d| {
                                d.child(self.order_filters(cx))
                                    .when(self.shows_installation_filter(), |d| {
                                        d.child(self.installation_filters(cx))
                                    })
                                    .when(self.manages_profiles(), |d| {
                                        d.child(self.kind_filters(cx))
                                    })
                                    .child(self.source_filters(cx))
                            })
                            .when_some(script_extender_toggle, |d, toggle| d.child(toggle))
                            .when(import, |d| d.child(self.nexus_import_button(cx)))
                            .when(import_deadlock, |d| {
                                d.child(
                                    crate::views::pill_button(
                                        "import-deadlock",
                                        "Import VPK or archive",
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_deadlock_archive(cx)
                                    })),
                                )
                            }),
                    )
                },
            )
            .when_some(
                self.snapshot.as_ref().filter(|s| s.uses_smapi()),
                |d, snapshot| d.child(self.smapi_controls(snapshot)),
            )
            .when_some(
                self.nexus_url()
                    .filter(|_| self.can_install_nexus())
                    .and_then(|_| self.nexus_sign_in_banner(cx)),
                |d, banner| d.child(banner),
            )
            .when(self.filter == 3, |d| d.child(self.plugins_view(cx)))
            .when(self.filter != 3 && waiting, |d| {
                let skeleton_rows = (f32::from(window.viewport_size().height) / row_height)
                    .ceil()
                    .max(2.) as usize;
                let card_h = ArtworkCard::height(width, self.card_ratio(), self.zoom, true);
                d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .pt(rems(1.3))
                        .flex()
                        .flex_col()
                        .children((0..skeleton_rows).map(|_| {
                            div()
                                .w_full()
                                .h(px(row_height))
                                .flex()
                                .gap(rems(1.25))
                                .px(rems(1.5))
                                .pb(rems(1.15))
                                .children((0..columns).map(|_| {
                                    div()
                                        .w(px(width))
                                        .h(px(card_h))
                                        .flex_none()
                                        .rounded(rems(0.8))
                                        .bg(rgba(0xffffff12))
                                }))
                        })),
                )
            })
            .when_some(
                (!warnings.is_empty()).then(|| warnings.join(" · ")),
                |d, warning| {
                    d.child(
                        div()
                            .px(rems(1.5))
                            .when(!workshop_warning, |d| {
                                d.text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            })
                            .whitespace_normal()
                            .text_color(rgb(0xffc4ab))
                            .child(warning),
                    )
                },
            )
            .when(self.filter != 3 && !waiting && empty, |d| {
                let hint = if self.query.is_empty() && self.filter == 0 {
                    "The connected catalogs returned no mods for this game."
                } else {
                    "Try a different filter or search."
                };
                d.child(crate::views::empty_state("No matching mods", Some(hint), None).flex_1())
            })
            .when(self.filter != 3 && !empty, |d| d.child(rows))
            .when(self.filter != 3 && !waiting && self.catalog_task.is_some(), |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(rems(0.75))
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(pill().p(rems(0.6)).child(spinner("mods-loading-page", 1.2))),
                )
            })
            .child(self.header(viewport, window, cx))
            .when(self.filters_open, |d| d.child(self.mods_filters_popover(cx)))
            .when(self.profiles_open, |d| {
                d.child(self.profile_menu(profile_bounds, cx))
            })
            .when(self.overwrite_open && !self.overwrite.is_empty(), |d| {
                d.child(self.overwrite_menu(overwrite_bounds, cx))
            })
            .when(self.dialog.is_some(), |d| d.child(self.profile_dialog(cx)))
            .into_any_element()
    }
}

const MOD_SOURCES: [&str; 7] = [
    "Raesir",
    "Nexus Mods",
    "GameBanana",
    "Steam Workshop",
    "Thunderstore",
    "Hexium",
    "ModWorkshop",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModFilterItem {
    Order(CatalogOrder),
    Install(u8),
    Kind(ModKindFilter),
    Source(Option<&'static str>),
}

impl ModBrowser {
    fn mods_filter_items(&self) -> Vec<ModFilterItem> {
        let mut items = vec![ModFilterItem::Order(CatalogOrder::All)];
        if raesir_backend::mods::can_discover_mods(&self.game) {
            items.push(ModFilterItem::Order(CatalogOrder::Trending));
        }
        items.push(ModFilterItem::Order(CatalogOrder::Downloads));
        if self.shows_installation_filter() {
            items.push(ModFilterItem::Install(0));
            items.push(ModFilterItem::Install(1));
            items.push(ModFilterItem::Install(2));
            if raesir_backend::mods::is_bethesda_game(&self.game) {
                items.push(ModFilterItem::Install(3));
            }
        }
        if self.manages_profiles() {
            items.push(ModFilterItem::Kind(ModKindFilter::All));
            items.push(ModFilterItem::Kind(ModKindFilter::Mods));
            items.push(ModFilterItem::Kind(ModKindFilter::Dependencies));
        }
        items.push(ModFilterItem::Source(None));
        for source in MOD_SOURCES {
            items.push(ModFilterItem::Source(Some(source)));
        }
        items
    }

    fn activate_mods_filter_item(&mut self, idx: usize, cx: &mut Context<Self>) {
        let items = self.mods_filter_items();
        let Some(&item) = items.get(idx) else {
            return;
        };
        match item {
            ModFilterItem::Order(order) => {
                if self.order != order {
                    self.order = order;
                    self.rebuild_rows(cx);
                    if self.filter != 1 {
                        self.load_discovery(None, false, false, cx);
                    }
                }
            }
            ModFilterItem::Install(filter) => {
                if self.filter != filter {
                    let was_local_only = self.filter == 1 || self.filter == 3;
                    self.filter = filter;
                    if filter == 1 || filter == 3 {
                        self.catalog_task = None;
                        self.refresh_mod_management(cx);
                    } else if was_local_only {
                        self.load_discovery(None, false, false, cx);
                    }
                    self.filter_rows(cx);
                }
            }
            ModFilterItem::Kind(kind) => {
                if self.kind_filter != kind {
                    self.kind_filter = kind;
                    self.filter_rows(cx);
                }
            }
            ModFilterItem::Source(source) => {
                self.source_filter = match source {
                    None => None,
                    Some(s) => (self.source_filter != Some(s)).then_some(s),
                };
                self.filter_rows(cx);
            }
        }
    }

    fn mods_filters_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = self.mods_filter_items();
        let focused_item = items.get(self.filters_focus).copied();
        let ring = |d: Stateful<Div>, item: ModFilterItem| {
            d.when(focused_item == Some(item), |d| {
                d.border_1()
                    .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                    .bg(rgba(crate::console::glyphs::FOCUS_BG))
            })
        };
        let section = |label: &'static str, content: Div| {
            div()
                .flex()
                .flex_col()
                .gap(rems(0.45))
                .child(
                    div()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(crate::theme::TEXT_DIM))
                        .child(label),
                )
                .child(content)
        };

        let online = raesir_backend::mods::can_discover_mods(&self.game);
        let order_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rems(0.25))
            .children(
                [
                    ("all", "Default order", CatalogOrder::All, true),
                    ("trending", "Trending", CatalogOrder::Trending, online),
                    ("install", "Most downloaded", CatalogOrder::Downloads, true),
                ]
                .into_iter()
                .enumerate()
                .filter(|(_, (_, _, _, show))| *show)
                .map(|(i, (name, label, order, _))| {
                    ring(
                        filter_button(("pop-mod-order", i), name, self.order == order, label),
                        ModFilterItem::Order(order),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.order != order {
                            this.order = order;
                            this.rebuild_rows(cx);
                            if this.filter != 1 {
                                this.load_discovery(None, false, false, cx);
                            }
                        }
                    }))
                }),
            );

        let bethesda = raesir_backend::mods::is_bethesda_game(&self.game);
        let mut install_choices: Vec<(&'static str, &'static str, u8)> = vec![
            ("all", "All mods", 0),
            ("installed", "Installed", 1),
            ("not-installed", "Not installed", 2),
        ];
        if bethesda {
            install_choices.push(("mods", "Plugins", 3));
        }
        let install_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rems(0.25))
            .children(
                install_choices
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, label, filter))| {
                        ring(
                            filter_button(
                                ("pop-mod-filter", i),
                                name,
                                self.filter == filter,
                                label,
                            ),
                            ModFilterItem::Install(filter),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.filter != filter {
                                let was_local_only = this.filter == 1 || this.filter == 3;
                                this.filter = filter;
                                if filter == 1 || filter == 3 {
                                    this.catalog_task = None;
                                    this.refresh_mod_management(cx);
                                } else if was_local_only {
                                    this.load_discovery(None, false, false, cx);
                                }
                                this.filter_rows(cx);
                            }
                        }))
                    }),
            );

        let kind_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rems(0.25))
            .children(
                [
                    ("all", "All", ModKindFilter::All),
                    ("mods", "Mods", ModKindFilter::Mods),
                    (
                        "cogged-wheel-system-symbolic",
                        "Dependencies",
                        ModKindFilter::Dependencies,
                    ),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (name, label, kind))| {
                    ring(
                        filter_button(("pop-mod-kind", i), name, self.kind_filter == kind, label),
                        ModFilterItem::Kind(kind),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.kind_filter != kind {
                            this.kind_filter = kind;
                            this.filter_rows(cx);
                        }
                    }))
                }),
            );

        let source_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rems(0.25))
            .child(
                ring(
                    filter_button(
                        "pop-mod-src-all",
                        "all",
                        self.source_filter.is_none(),
                        "All mod sources",
                    ),
                    ModFilterItem::Source(None),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.source_filter = None;
                    this.filter_rows(cx);
                })),
            )
            .children(MOD_SOURCES.into_iter().enumerate().map(|(i, source)| {
                ring(
                    header::button_tooltip(
                        header::button_shell(
                            ("pop-mod-src", i),
                            self.source_filter == Some(source),
                        ),
                        source,
                    )
                    .child(crate::icons::mod_source_icon(source)),
                    ModFilterItem::Source(Some(source)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.source_filter = (this.source_filter != Some(source)).then_some(source);
                    this.filter_rows(cx);
                }))
            }));

        div()
            .id("mods-filters-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(crate::theme::SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.filters_open = false;
                    cx.notify();
                }),
            )
            .child(
                crate::theme::ink_panel()
                    .id("mods-filters-popover")
                    .occlude()
                    .absolute()
                    .top(rems(4.3))
                    .left(rems(28.))
                    .w(rems(28.))
                    .rounded(rems(1.25))
                    .p(rems(1.1))
                    .flex()
                    .flex_col()
                    .gap(rems(0.85))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(1.25))
                            .text_color(rgb(crate::theme::TEXT_HI))
                            .child("Filters & Sort"),
                    )
                    .child(section("Sort", order_row))
                    .when(self.shows_installation_filter(), |d| {
                        d.child(section("Install", install_row))
                    })
                    .when(self.manages_profiles(), |d| {
                        d.child(section("Type", kind_row))
                    })
                    .child(section("Source", source_row)),
            )
            .into_any_element()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedVersion {
    numbers: Vec<u64>,
    stable: bool,
}

impl Ord for ParsedVersion {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| self.stable.cmp(&other.stable))
    }
}

impl PartialOrd for ParsedVersion {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn dedupe_key(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn parse_version(raw: &str) -> Option<ParsedVersion> {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = trimmed.split('+').next().unwrap_or(trimmed);
    let (numeric, pre) = match core.split_once('-') {
        Some((n, p)) => (n, Some(p)),
        None => (core, None),
    };
    let mut numbers = Vec::new();
    let mut has_suffix = pre.is_some_and(|p| !p.is_empty());
    for part in numeric.split('.') {
        if part.is_empty() {
            return None;
        }
        let digits_end = part
            .bytes()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(part.len());
        if digits_end == 0 {
            return None;
        }
        if digits_end < part.len() {
            has_suffix = true;
        }
        numbers.push(part[..digits_end].parse::<u64>().ok()?);
    }
    if numbers.is_empty() {
        return None;
    }
    while numbers.len() > 1 && numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(ParsedVersion {
        numbers,
        stable: !has_suffix,
    })
}

fn provider_priority(source: &str) -> u8 {
    match source {
        "Thunderstore" => 6,
        "Steam Workshop" => 5,
        "Hexium" => 4,
        "ModWorkshop" => 3,
        "GameBanana" => 2,
        "Nexus Mods" => 1,
        _ => 0,
    }
}

fn row_rank(row: &Row) -> (Option<ParsedVersion>, u8) {
    (
        parse_version(&row.available_version),
        provider_priority(&row.source),
    )
}

fn dedupe_indices(rows: &[Row], indices: Vec<usize>, defer_local_tail: bool) -> Vec<usize> {
    struct Group {
        best_idx: usize,
        best_rank: (Option<ParsedVersion>, u8),
        multiple_providers: bool,
        has_non_tail: bool,
        emitted: bool,
    }

    let keys: Vec<String> = indices
        .iter()
        .map(|&idx| dedupe_key(&rows[idx].title))
        .collect();
    let mut groups: HashMap<&str, Group> = HashMap::new();
    for (&idx, key) in indices.iter().zip(&keys) {
        if key.is_empty() {
            continue;
        }
        let row = &rows[idx];
        let rank = row_rank(row);
        groups
            .entry(key.as_str())
            .and_modify(|group| {
                if rows[group.best_idx].source != row.source {
                    group.multiple_providers = true;
                }
                if !row.local_tail {
                    group.has_non_tail = true;
                }
                if rank > group.best_rank {
                    group.best_idx = idx;
                    group.best_rank = rank.clone();
                }
            })
            .or_insert(Group {
                best_idx: idx,
                best_rank: rank,
                multiple_providers: false,
                has_non_tail: !row.local_tail,
                emitted: false,
            });
    }

    let mut result = Vec::with_capacity(indices.len());
    for (&idx, key) in indices.iter().zip(&keys) {
        let row = &rows[idx];
        let Some(group) = (!key.is_empty())
            .then(|| groups.get_mut(key.as_str()))
            .flatten()
        else {
            if !(defer_local_tail && row.local_tail) {
                result.push(idx);
            }
            continue;
        };
        if !group.multiple_providers {
            if !(defer_local_tail && row.local_tail) {
                result.push(idx);
            }
            continue;
        }
        if defer_local_tail && !group.has_non_tail {
            continue;
        }
        if !group.emitted {
            group.emitted = true;
            result.push(group.best_idx);
        } else if idx != group.best_idx
            && row.source == rows[group.best_idx].source
            && !(defer_local_tail && row.local_tail)
        {
            result.push(idx);
        }
    }
    result
}

fn filter_by_kind(rows: &[Row], indices: Vec<usize>, kind: ModKindFilter) -> Vec<usize> {
    indices
        .into_iter()
        .filter(|&i| kind.matches(rows[i].dependency))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ModKindFilter, Row, dedupe_indices, filter_by_kind};

    fn row(id: &str, title: &str, source: &str, version: &str) -> Row {
        Row {
            id: id.into(),
            title: title.into(),
            owner: "Author".into(),
            description: String::new(),
            version: version.into(),
            available_version: version.into(),
            page: None,
            installed: false,
            enabled: true,
            dependency: false,
            search: String::new(),
            remote: false,
            local_tail: false,
            icon: String::new(),
            source: source.into(),
        }
    }

    #[test]
    fn dedupe_picks_higher_available_version_across_providers() {
        let rows = vec![
            row("Owner-Mod", "Azu Crafty Boxes", "Thunderstore", "1.5.0"),
            row("hexium:Owner-Mod", "AzuCraftyBoxes", "Hexium", "1.8.0"),
            row("nexus:12", "Azu Crafty Boxes", "Nexus Mods", "2.0.0"),
        ];
        let out = dedupe_indices(&rows, vec![0, 1, 2], false);
        assert_eq!(out, vec![2]);
    }

    #[test]
    fn dedupe_breaks_equal_version_ties_in_provider_priority_order() {
        let sources = [
            "Nexus Mods",
            "GameBanana",
            "ModWorkshop",
            "Hexium",
            "Steam Workshop",
            "Thunderstore",
        ];
        // Pairwise check every adjacent tier in the priority order.
        for pair in sources.windows(2) {
            let rows = vec![
                row("low", "Shared Mod", pair[0], "1.2.0"),
                row("high", "Shared_Mod", pair[1], "v1.2"),
            ];
            let out = dedupe_indices(&rows, vec![0, 1], false);
            assert_eq!(out, vec![1], "{} should beat {}", pair[1], pair[0]);
        }
    }

    #[test]
    fn dedupe_handles_prereleases_and_missing_versions() {
        let rows = vec![
            row("hx", "Cool Mod", "Hexium", "1.0.0-beta.1"),
            row("nx", "Cool Mod", "Nexus Mods", "1.0.0"),
        ];
        assert_eq!(dedupe_indices(&rows, vec![0, 1], false), vec![1]);

        let unversioned = vec![
            row("gb", "No Version", "GameBanana", ""),
            row("ws", "No Version", "Steam Workshop", ""),
            row("mw", "No Version", "ModWorkshop", "Latest file"),
        ];
        assert_eq!(dedupe_indices(&unversioned, vec![0, 1, 2], false), vec![1]);
    }

    #[test]
    fn dedupe_never_collapses_same_provider_entries_and_uses_available_version() {
        let mut ts = row("ts", "My Mod", "Thunderstore", "1.0.0");
        ts.installed = true;
        ts.available_version = "2.0.0".into();
        let hx = row("hexium:ts", "My Mod", "Hexium", "1.5.0");
        let same_a = row("nx1", "Reshade", "Nexus Mods", "1.0.0");
        let same_b = row("nx2", "Reshade", "Nexus Mods", "2.0.0");
        let rows = vec![ts, hx, same_a, same_b];
        assert_eq!(dedupe_indices(&rows, vec![0, 1, 2, 3], false), vec![0, 2, 3]);
    }

    #[test]
    fn dedupe_places_winner_at_first_slot_even_if_from_local_tail() {
        let mut nx = row("nexus:1", "Valheim Plus", "Nexus Mods", "1.0.0");
        nx.remote = true;
        let mut ts = row("Grantapher-ValheimPlus", "Valheim Plus", "Thunderstore", "1.2.0");
        ts.local_tail = true;
        let mut tail_only = row("Only-Tail", "Tail Mod", "Thunderstore", "1.0.0");
        tail_only.local_tail = true;
        let rows = vec![nx, tail_only, ts];
        assert_eq!(dedupe_indices(&rows, vec![0, 1, 2], true), vec![2]);
    }

    #[test]
    fn kind_filter_defaults_to_mods_and_separates_dependencies() {
        assert_eq!(ModKindFilter::default(), ModKindFilter::Mods);
        let mut user_mod = row("Owner-Main", "Main Mod", "Thunderstore", "1.0.0");
        user_mod.installed = true;
        let mut dep_ts = row("Owner-Lib", "Shared Lib", "Thunderstore", "2.0.0");
        dep_ts.installed = true;
        dep_ts.dependency = true;
        let dep_hx = row("hexium:Owner-Lib", "Shared Lib", "Hexium", "2.0.0");
        let rows = vec![user_mod, dep_ts, dep_hx];

        let deduped = dedupe_indices(&rows, vec![0, 1, 2], false);
        assert_eq!(deduped, vec![0, 1]);
        assert_eq!(filter_by_kind(&rows, deduped.clone(), ModKindFilter::Mods), vec![0]);
        assert_eq!(
            filter_by_kind(&rows, deduped.clone(), ModKindFilter::Dependencies),
            vec![1]
        );
        assert_eq!(
            filter_by_kind(&rows, deduped, ModKindFilter::All),
            vec![0, 1]
        );
    }
}
