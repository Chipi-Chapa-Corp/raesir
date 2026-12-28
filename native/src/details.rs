use crate::{
    Launcher,
    backend::Backend,
    game_activity::{PlayButton, game_action_button},
    header::{self, Tooltip, action_button, pill, spinner},
    icons::{icon, rating_image, system_icon},
    smooth_scroll::SmoothWheel,
    theme,
    views::{
        ArtworkCard, CardTilt, favorite_icon, pill_button as text_button, popover_layer,
        primary_button, secondary_button, segment, segment_base, segmented, segmented_with_bumpers,
    },
};
use gpui::{prelude::*, *};
use raesir_backend::{details::Details, model::LibraryGame};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
mod description;
mod extras;
mod game_header;
mod header_art;
use header_art::{Format as ArtFormat, HeaderArt, Poster};
mod live_stats;
mod mod_view;
pub(crate) use mod_view::open_link;
mod player_stats;
mod reviews;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn find_library_match<'a>(
    games: &'a [crate::Game],
    target: &LibraryGame,
) -> Option<&'a LibraryGame> {
    games
        .iter()
        .find(|g| g.source.key == target.key)
        .or_else(|| {
            let group = raesir_backend::store_search::store_group_key(target);
            games.iter().find(|g| {
                g.source.store == target.store
                    && raesir_backend::store_search::store_group_key(&g.source) == group
            })
        })
        .map(|g| &g.source)
}

pub(crate) fn merge_store_game(current: &LibraryGame, updated: &LibraryGame) -> LibraryGame {
    let mut next = updated.clone();
    if next.cover.is_none()
        && let Some(cover) = &current.cover
        && (!std::path::Path::new(cover).is_absolute() || std::path::Path::new(cover).is_file())
    {
        next.cover = Some(cover.clone());
    }
    if next.store_page.is_none() {
        next.store_page = current.store_page.clone();
    }
    next
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum OwnedOfferAction {
    PlayButton(PlayButton),
    Download { label: String, tip: String },
    Play,
    Install { tip: String },
}

fn owned_offer_action(
    offer: &raesir_backend::store_search::StoreItem,
    play_button: Option<PlayButton>,
    download: Option<&raesir_backend::steam_control::Progress>,
) -> Option<OwnedOfferAction> {
    if !offer.owned_on_store {
        return None;
    }
    if let Some(button) = play_button {
        return Some(OwnedOfferAction::PlayButton(button));
    }
    if let Some(progress) = download.filter(|p| {
        raesir_backend::actions::install_limitation(&offer.game).is_none()
            && crate::downloads::has_primary_action(p)
    }) {
        return Some(OwnedOfferAction::Download {
            label: progress.label(),
            tip: crate::downloads::button_tip(progress),
        });
    }
    if raesir_backend::catalog::local(&offer.game.installations) && offer.game.launch.is_some() {
        return Some(OwnedOfferAction::Play);
    }
    if raesir_backend::actions::can_install(&offer.game) {
        let tip = offer
            .game
            .install
            .as_ref()
            .and_then(|a| a.note.clone())
            .unwrap_or_else(|| "Install".into());
        return Some(OwnedOfferAction::Install { tip });
    }
    None
}

type MeasuredBounds = Rc<Cell<Bounds<Pixels>>>;

const SECTION_TOP_MARGIN: f32 = 4.75;

fn measured(
    id: &'static str,
    bounds: &MeasuredBounds,
    section: impl IntoElement,
) -> Stateful<Div> {
    let bounds = bounds.clone();
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_col()
        .child(section)
        .on_prepaint(move |paint, _, _| bounds.set(paint.bounds))
}

fn section_outline(section: Div, focused: bool) -> Div {
    section.when(focused, theme::focus_ring)
}

fn reveal_delta(section: Bounds<Pixels>, viewport: Bounds<Pixels>, rem: Pixels) -> Pixels {
    let above = section.top() - viewport.top() - rem * SECTION_TOP_MARGIN;
    let below = section.bottom() + rem - viewport.bottom();
    above.min(below.max(px(0.)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailsPadFocus {
    Action(usize),
    Media,
    Achievements,
    About,
    ReviewFilter(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DetailsPadOutcome {
    Handled,
    Close,
    OpenMods(String),
    OpenMenu(String, Point<Pixels>),
    Action(String, &'static str),
}

pub struct DetailsPage {
    pad_focus: Option<DetailsPadFocus>,
    game: LibraryGame,
    library_variants: Vec<LibraryGame>,
    store_offers: Vec<raesir_backend::store_search::StoreItem>,
    offer_downloads: HashMap<String, raesir_backend::steam_control::Progress>,
    offer_play_buttons: HashMap<String, PlayButton>,
    pending_store_offer: Option<String>,
    steam_claim_available: bool,
    epic_v2_checkout_available: bool,
    mod_context: Option<ModContext>,
    _mod_subscription: Option<Subscription>,
    download_progress: Option<raesir_backend::steam_control::Progress>,
    play_button: Option<PlayButton>,
    compatibility: Option<crate::library::CompatibilityStatus>,
    poster: Option<Arc<RenderImage>>,
    poster_blur: Option<Arc<RenderImage>>,
    hero_image: Option<Arc<RenderImage>>,
    hero_logo: Option<Arc<RenderImage>>,
    hero_task: Option<Task<()>>,
    backend: Arc<Backend>,
    owner: WeakEntity<Launcher>,
    data: Option<Arc<Details>>,
    loading: bool,
    enriching: bool,
    error: Option<String>,
    task: Option<Task<()>>,
    stats: Option<Arc<raesir_backend::player_stats::PlayerStats>>,
    stats_task: Option<Task<()>>,
    stats_loading: bool,
    hltb: Option<raesir_backend::hltb::HltbEntry>,
    hltb_task: Option<Task<()>>,
    achievements_open: bool,
    hidden_achievements_expanded: bool,
    achievement_rows: ListState,
    achievement_order: Vec<player_stats::AchievementRow>,
    achievement_focus: FocusHandle,
    achievement_wheel: SmoothWheel,
    achievement_frame_pending: bool,
    playtime_open: bool,
    playtime_focus: FocusHandle,
    playtime_scroll: ScrollHandle,
    playtime_history: Option<raesir_backend::game_sessions::GameSessionHistory>,
    images: HashMap<String, Arc<RenderImage>>,
    image_blurs: HashMap<String, Arc<RenderImage>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    animations: HashMap<usize, description::AnimationSlot>,
    selected: usize,
    reviews_visible: usize,
    player: Option<Entity<crate::video::Player>>,
    player_events: Option<Subscription>,
    fullscreen: bool,
    scroll: ScrollHandle,
    scroll_bounds: Rc<Cell<Bounds<Pixels>>>,
    achievements_bounds: MeasuredBounds,
    about_bounds: MeasuredBounds,
    media_bounds: MeasuredBounds,
    reviews_bounds: MeasuredBounds,
    media_scroll: ScrollHandle,
    strip_bounds: Rc<Cell<Bounds<Pixels>>>,
    about_expanded: bool,
    compat_expanded: HashSet<usize>,
    compat_cards: HashMap<String, Arc<RenderImage>>,
    compat_pending: HashMap<String, Arc<AtomicBool>>,
    compat_failed: HashSet<String>,
    compat_tilt: CardTilt,
    review_state: reviews::State,
    extras: extras::ExtrasState,
    live_stats: live_stats::LiveStatsState,
    filter_menu: Option<(usize, usize)>,
    filter_bounds: [Rc<Cell<Bounds<Pixels>>>; 6],
    filter_focus: FocusHandle,
    return_focus: FocusHandle,
    wheel: SmoothWheel,
    frame_pending: bool,
    cleanup_registered: bool,
}

#[derive(Clone)]
pub(crate) struct ModContext {
    pub browser: WeakEntity<crate::mods::ModBrowser>,
    pub id: String,
    pub version: String,
}

impl DetailsPage {
    fn new(
        source: LibraryGame,
        poster: Option<Arc<RenderImage>>,
        backend: Arc<Backend>,
        owner: WeakEntity<Launcher>,
        return_focus: FocusHandle,
        download_progress: Option<raesir_backend::steam_control::Progress>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            pad_focus: None,
            game: source,
            library_variants: Vec::new(),
            store_offers: Vec::new(),
            offer_downloads: HashMap::new(),
            offer_play_buttons: HashMap::new(),
            pending_store_offer: None,
            steam_claim_available: false,
            epic_v2_checkout_available: false,
            download_progress,
            play_button: None,
            compatibility: None,
            poster_blur: poster.as_deref().and_then(crate::artwork::blurred_render),
            poster,
            hero_image: None,
            hero_logo: None,
            hero_task: None,
            backend,
            owner,
            data: None,
            loading: true,
            enriching: false,
            error: None,
            task: None,
            stats: None,
            stats_task: None,
            stats_loading: true,
            hltb: None,
            hltb_task: None,
            achievements_open: false,
            hidden_achievements_expanded: false,
            achievement_rows: ListState::new(0, ListAlignment::Top, px(200.)),
            achievement_order: Vec::new(),
            achievement_focus: cx.focus_handle(),
            achievement_wheel: SmoothWheel::default(),
            achievement_frame_pending: false,
            playtime_open: false,
            playtime_focus: cx.focus_handle(),
            playtime_scroll: ScrollHandle::new(),
            playtime_history: None,
            images: HashMap::new(),
            image_blurs: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            animations: HashMap::new(),
            selected: 0,
            reviews_visible: 4,
            player: None,
            player_events: None,
            fullscreen: false,
            scroll: ScrollHandle::new(),
            scroll_bounds: Rc::new(Cell::new(Bounds::default())),
            achievements_bounds: MeasuredBounds::default(),
            about_bounds: MeasuredBounds::default(),
            media_bounds: MeasuredBounds::default(),
            reviews_bounds: MeasuredBounds::default(),
            media_scroll: ScrollHandle::new(),
            strip_bounds: Rc::new(Cell::new(Bounds::default())),
            about_expanded: false,
            compat_expanded: HashSet::new(),
            compat_cards: HashMap::new(),
            compat_pending: HashMap::new(),
            compat_failed: HashSet::new(),
            compat_tilt: CardTilt::default(),
            review_state: reviews::State::new(cx),
            extras: extras::ExtrasState::new(cx),
            live_stats: live_stats::LiveStatsState::new(cx),
            filter_menu: None,
            filter_bounds: std::array::from_fn(|_| Rc::new(Cell::new(Bounds::default()))),
            filter_focus: cx.focus_handle(),
            return_focus,
            wheel: SmoothWheel::default(),
            frame_pending: false,
            cleanup_registered: false,
            mod_context: None,
            _mod_subscription: None,
        }
    }

    pub(crate) fn for_mod(
        source: LibraryGame,
        data: Details,
        poster: Option<Arc<RenderImage>>,
        backend: Arc<Backend>,
        owner: WeakEntity<Launcher>,
        return_focus: FocusHandle,
        context: ModContext,
        cx: &mut Context<Self>,
    ) -> Self {
        let browser = context.browser.upgrade();
        let mut page = Self::new(
            source,
            poster,
            backend,
            owner,
            return_focus,
            None,
            cx,
        );
        page.mod_context = Some(context);
        page.data = Some(Arc::new(data));
        page.loading = false;
        page.enriching = false;
        page.stats_loading = false;
        page._mod_subscription = browser.map(|browser| {
            cx.observe(&browser, |this, browser, cx| {
                if let Some(context) = &mut this.mod_context {
                    let poster = browser.read(cx).mod_poster(&context.id);
                    if let Some(version) = browser.read(cx).mod_version(&context.id) {
                        context.version = version;
                    }
                    this.set_poster(poster);
                }
                cx.notify();
            })
        });
        page
    }

    pub(crate) fn load_mod(
        &mut self,
        game: LibraryGame,
        id: String,
        nexus_domain: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let cache_key = format!(
            "{}\n{}\n{}",
            game.key,
            id,
            nexus_domain.as_deref().unwrap_or("")
        );
        self.compat_expanded.clear();
        self.compat_tilt.clear();
        for cancel in self.compat_pending.values() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.compat_pending.clear();
        self.compat_failed.clear();
        if let Some(remembered) = backend.remembered_mod_details(&cache_key) {
            self.loading = false;
            self.apply_mod_install_blocker(&remembered, cx);
            self.data = Some(remembered);
            cx.notify();
            return;
        }
        self.loading = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.mod_details(&game, &id, nexus_domain.as_deref()) })
                .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                this.enriching = false;
                match result {
                    Ok(mut data) => {
                        if data.description.is_empty()
                            && let Some(previous) = &this.data
                        {
                            data.description.clone_from(&previous.description);
                        }
                        let data = this.backend.remember_mod_details(&cache_key, data);
                        this.apply_mod_install_blocker(&data, cx);
                        this.data = Some(data);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn apply_mod_install_blocker(&self, data: &Details, cx: &mut Context<Self>) {
        if let Some(context) = &self.mod_context
            && let Some(reason) = data
                .mod_metadata
                .as_ref()
                .and_then(|metadata| metadata.install_blocker.clone())
            && let Some(browser) = context.browser.upgrade()
        {
            browser.update(cx, |browser, cx| {
                browser.block_install(context.id.clone(), reason, cx);
            });
        }
    }
}

/// Viewer images may resolve to a larger file than the gallery image for one URL.
fn media_key(url: &str, full_size: bool) -> String {
    if full_size {
        format!("viewer\n{url}")
    } else {
        url.to_owned()
    }
}

/// Cached details younger than six hours with complete store metadata skip the refresh.
fn details_fresh(data: &Details, game: &LibraryGame) -> bool {
    raesir_backend::util::unix_now().saturating_sub(data.updated) < 21600
        && (data.description.is_empty() || data.description_html.is_some())
        && (!matches!(game.store.as_str(), "epic" | "epic_v2" | "ea" | "ubisoft")
            || data.store_url.is_some())
}

fn header_frame() -> Div {
    div()
        .relative()
        .flex_none()
        .rounded(rems(1.4))
        .overflow_hidden()
        .bg(rgba(0x101010b3))
        .shadow_lg()
}

fn cover_contents(frame: Div, poster: Option<Poster>, is_game: bool) -> Div {
    match poster {
        Some((image, _)) if is_game => frame.child(
            img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(rems(1.4)),
        ),
        Some((image, blurred)) => frame.child(image_layers(image, blurred, 1.4)),
        None => frame.flex().items_center().justify_center().child(
            icon(if is_game {
                "game-buttons-symbolic"
            } else {
                "mods"
            })
            .size(rems(3.))
            .text_color(rgb(0x777b7a)),
        ),
    }
}

/// Fills nearly matching frames and letterboxes other images over a blurred copy.
fn image_layers(
    image: Arc<RenderImage>,
    blurred: Option<Arc<RenderImage>>,
    radius: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let image_size = image.size(0);
            let ratio = image_size.width.0 as f32 / image_size.height.0 as f32;
            let frame_ratio = bounds.size.width / bounds.size.height;
            let radius = window.rem_size() * radius;
            let paint = |window: &mut Window, image, fitted, radius: Pixels| {
                if let Err(error) =
                    window.paint_image(bounds, fitted, radius.into(), 0., image, 0, false)
                {
                    eprintln!("Could not paint detail artwork: {error}");
                }
            };
            if (ratio / frame_ratio - 1.).abs() < 0.02 {
                let fitted = ObjectFit::Cover.get_bounds(bounds, image_size);
                paint(window, image, fitted, radius);
                return;
            }

            if let Some(blurred) = blurred {
                let blur_size = blurred.size(0);
                let mut fitted = ObjectFit::Cover.get_bounds(bounds, blur_size);
                if blur_size.width.0.min(blur_size.height.0) > 2 {
                    // Sample inside the small texture so atlas filtering cannot darken its edges.
                    fitted = fitted.dilate(fitted.size.width / blur_size.width.0 as f32);
                }
                paint(window, blurred, fitted, radius);
                window.paint_quad(
                    PaintQuad::new(bounds)
                        .corner_radii(radius)
                        .background(rgba(0x00000040)),
                );
            }
            let fitted = ObjectFit::Contain.get_bounds(bounds, image_size);
            let inset = fitted.origin - bounds.origin;
            // Round only as much as needed to keep the image inside the frame corners.
            let image_radius = (radius - inset.x.max(inset.y)).max(px(0.));
            paint(window, image, fitted, image_radius);
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn panel() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(1.))
        .rounded(rems(1.4))
        .p(rems(1.5))
        .bg(rgba(0x1c1c1cb3))
}
fn heading(label: &'static str) -> Div {
    div()
        .text_size(rems(1.4))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}
fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(rems(1.125))
        .text_color(rgb(0xb5c9bf))
        .whitespace_normal()
        .child(text.into())
}
fn paragraph(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(rems(1.125))
        .line_height(rems(1.75))
        .whitespace_normal()
        .child(text.into())
}
fn review_paragraph(text: String) -> Div {
    paragraph(wrap_long_words(&text)).w_full().min_w_0()
}
pub(crate) fn wrap_long_words(text: &str) -> String {
    let text = text.replace('\t', " ");
    let mut wrapped = String::with_capacity(text.len());
    for word in text.split_inclusive(char::is_whitespace) {
        if word.graphemes(true).count() > 40 {
            for grapheme in word.graphemes(true) {
                wrapped.push_str(grapheme);
                if !grapheme.chars().all(char::is_whitespace) {
                    wrapped.push('\u{200b}');
                }
            }
        } else {
            wrapped.push_str(word);
        }
    }
    wrapped
}
const BUBBLE_HOVER_BACKGROUND: u32 = 0x303030b3;

fn bubble() -> Div {
    pill()
        .min_h(rems(3.3))
        .px(rems(1.))
        .py(rems(0.75))
        .gap(rems(0.6))
}
fn client_icon(client: &str, store: &str) -> &'static str {
    match client {
        "Xbox" => return "xbox",
        "Steam" => return "steam",
        "EA app" | "Origin" => return "ea",
        "Ubisoft Connect" => return "ubisoft",
        "Epic" => return "epic",
        "Epic v2" | "Epic Preview" => return "epic_v2",
        "GOG" => return "gog",
        _ => {}
    }
    match store {
        "steam" => "steam",
        "epic" => "epic",
        "epic_v2" => "epic_v2",
        "gog" => "gog",
        "ea" => "ea",
        "ubisoft" => "ubisoft",
        "wargaming" => "wargaming",
        "sideload" => "sideload",
        "emulated" => "emulated",
        _ => "xbox",
    }
}
fn skeleton_line(width: f32) -> Div {
    div()
        .w(relative(width))
        .h(rems(1.125))
        .my(rems(0.3125))
        .rounded(rems(0.35))
        .bg(rgba(0xffffff20))
}
fn skeleton_block(width: f32, height: f32) -> Div {
    div()
        .w(rems(width))
        .h(rems(height))
        .rounded(rems(0.8))
        .bg(rgba(0xffffff20))
}
fn skeleton_lines(widths: &[f32]) -> Div {
    div()
        .flex()
        .flex_col()
        .children(widths.iter().copied().map(skeleton_line))
}
fn facts_panel() -> Div {
    panel()
        .min_w_0()
        .max_w(rems(27.))
        .p(rems(1.15))
        .gap(rems(0.5))
}

fn about_skeleton() -> Div {
    panel()
        .child(heading("About"))
        .child(skeleton_lines(&[1., 0.98, 0.72]))
        .child(skeleton_block(6.55, 3.).rounded_full())
}

fn gallery_frame() -> Div {
    div()
        .relative()
        .w_full()
        .aspect_ratio(16. / 9.)
        .rounded(rems(1.2))
        .overflow_hidden()
        .shadow_md()
        .bg(rgba(0x101010b3))
}

fn gallery_skeleton() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(0.9))
        .child(gallery_frame())
        .child(
            div()
                .flex()
                .justify_center()
                .gap(rems(0.6))
                .h(rems(4.))
                .overflow_hidden()
                .children(
                    (0..6).map(|_| skeleton_block(7., 4.).flex_none().rounded(rems(0.7))),
                ),
        )
}

fn content_skeleton() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(1.25))
        .child(about_skeleton())
        .child(gallery_skeleton())
        .child(reviews::reviews_skeleton())
}
impl Launcher {
    pub(crate) fn details_page<'a>(&self, key: &str, cx: &'a App) -> Option<&'a DetailsPage> {
        let page = self.details.as_ref()?.read(cx);
        (page.game.key == key).then_some(page)
    }

    pub fn dismiss_details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(page) = self.details.clone() else {
            return false;
        };
        if !page.update(cx, |page, cx| {
            if page.playtime_open {
                page.close_playtime(window, cx);
                true
            } else if page.live_stats.open {
                page.close_online_stats(window, cx);
                true
            } else if page.achievements_open {
                page.close_achievements(window, cx);
                true
            } else if page.has_extra_modal_open() {
                page.close_extra_modals(window, cx);
                true
            } else if page.filter_menu.is_some() {
                page.close_filter(window, cx);
                true
            } else if page.extras.personal_open {
                page.dismiss_personal(window, cx);
                true
            } else {
                page.exit_fullscreen(window, cx)
            }
        }) {
            self.details = None;
        }
        cx.notify();
        true
    }
    pub fn open_details(&mut self, key: &str, cx: &mut Context<Self>) {
        if self
            .details
            .as_ref()
            .is_some_and(|page| page.read(cx).game.key == key)
        {
            self.close_downloads(cx);
            return;
        }
        let Some(game) = self
            .active_games()
            .iter()
            .find(|g| g.source.key == key)
            .or_else(|| self.games.iter().find(|g| g.source.key == key))
        else {
            return;
        };
        let store_offers = self
            .in_store_mode()
            .then(|| self.store_listings.get(key).map(|l| l.offers.clone()))
            .flatten()
            .unwrap_or_default();
        let mut source = game.source.clone();
        source.title.clone_from(&game.title);
        let full_poster = game.poster.clone();
        let needs_poster = full_poster.is_none();
        let initial_poster = full_poster.or_else(|| game.card_poster.clone());
        let initial_poster_id = initial_poster.as_ref().map(|image| image.id);
        let backend = self.backend.clone();
        let owner = cx.weak_entity();
        self.game_menu = None;
        self.menu = false;
        self.close_downloads(cx);
        let return_focus = self.focus.clone();
        let download_progress = self.display_progress(key);
        let offer_downloads: HashMap<_, _> = store_offers
            .iter()
            .filter_map(|offer| {
                self.display_progress(&offer.game.key)
                    .map(|progress| (offer.game.key.clone(), progress))
            })
            .collect();
        let poster_source = source.clone();
        let poster_backend = backend.clone();
        let steam_claim_available = self.steam_claim_available;
        let epic_v2_checkout_available = self.epic_v2_checkout_available;
        let pending_store_offer = self.store_claim_task.as_ref().map(|(k, _)| k.clone());
        let library_variants: Vec<LibraryGame> = if self.in_store_mode() {
            Vec::new()
        } else {
            let mut variants = Vec::new();
            if let Some(primary_idx) = self
                .games
                .iter()
                .position(|g| g.source.key == key)
            {
                let mut group_indices = vec![primary_idx];
                if let Some(alts) = self.duplicate_alts.get(&primary_idx) {
                    group_indices.extend(alts.iter().copied());
                } else if let Some((&p, alts)) = self
                    .duplicate_alts
                    .iter()
                    .find(|(_, alts)| alts.contains(&primary_idx))
                {
                    group_indices.clear();
                    group_indices.push(p);
                    group_indices.extend(alts.iter().copied());
                }
                if group_indices.len() > 1 {
                    for idx in group_indices {
                        if let Some(g) = self.games.get(idx) {
                            variants.push(g.source.clone());
                        }
                    }
                }
            }
            variants
        };
        let page = cx.new(|cx| {
            let mut page = DetailsPage::new(
                source,
                initial_poster,
                backend,
                owner,
                return_focus,
                download_progress,
                cx,
            );
            page.library_variants = library_variants;
            page.store_offers = store_offers;
            page.offer_downloads = offer_downloads;
            page.steam_claim_available = steam_claim_available;
            page.epic_v2_checkout_available = epic_v2_checkout_available;
            page.pending_store_offer = pending_store_offer;
            if self.console_mode || self.desktop_pad.visible {
                page.pad_focus = Some(DetailsPadFocus::Action(0));
            }
            page
        });
        page.update(cx, |page, cx| {
            page.update_play_button(self, cx);
            page.update_compatibility(self, cx);
            page.load(cx);
            page.load_hero(cx);
            page.load_stats(cx);
            page.load_hltb(false, cx);
            page.check_proton_reviews(cx);
        });
        if needs_poster {
            let page_weak = page.downgrade();
            let game_key = poster_source.key.clone();
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move {
                        crate::artwork::load_poster(&poster_backend.cache, &poster_source)
                    })
                    .await;
                if let Some(poster) = loaded {
                    this.update(cx, |this, _| {
                        if let Some(game) = this
                            .active_games_mut()
                            .iter_mut()
                            .find(|game| game.source.key == game_key)
                        {
                            game.poster = Some(poster.clone());
                        }
                    })
                    .ok();
                    page_weak
                        .update(cx, |page, cx| {
                            if page.poster.as_ref().map(|image| image.id) == initial_poster_id {
                                page.set_poster(Some(poster));
                                cx.notify();
                            }
                        })
                        .ok();
                }
            })
            .detach();
        }
        if self.console_mode || self.desktop_pad.visible {
            page.update(cx, |page, _| {
                if !page.details_action_kinds().is_empty() {
                    page.pad_focus = Some(DetailsPadFocus::Action(0));
                }
            });
        }
        self.details = Some(page);
        cx.notify();
    }
}
impl DetailsPage {
    pub(crate) fn game(&self) -> &LibraryGame {
        &self.game
    }

    pub(crate) fn load_hero(&mut self, cx: &mut Context<Self>) {
        if self.mod_context.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        self.hero_task = Some(cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { crate::artwork::load_hero(&backend, &game) })
                .await;
            this.update(cx, |this, cx| {
                this.hero_image = loaded.hero;
                this.hero_logo = loaded.logo;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn set_hltb_entry(
        &mut self,
        entry: Option<raesir_backend::hltb::HltbEntry>,
        cx: &mut Context<Self>,
    ) {
        self.hltb = entry;
        cx.notify();
    }

    pub(crate) fn reload_hltb(&mut self, force: bool, cx: &mut Context<Self>) {
        self.load_hltb(force, cx);
    }

    pub(crate) fn apply_game_settings_change(
        &mut self,
        updated: LibraryGame,
        refresh_artwork: bool,
        reload_details: bool,
        reload_hltb: bool,
        cx: &mut Context<Self>,
    ) {
        self.game = updated;
        if refresh_artwork {
            self.set_poster(None);
        }
        if reload_details {
            self.data = None;
            self.load(cx);
        }
        if reload_hltb {
            self.load_hltb(false, cx);
        }
        cx.notify();
    }

    fn load_hltb(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.mod_context.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        let year = self
            .data
            .as_ref()
            .and_then(|d| raesir_backend::hltb::release_year(&d.released));
        if !force
            && let Some(cached) = backend.cached_hltb(&game)
        {
            self.hltb = cached;
            cx.notify();
            return;
        }
        self.hltb_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.fetch_hltb(&game, year, force) })
                .await;
            if let Ok(entry) = result {
                this.update(cx, |this, cx| {
                    this.hltb = entry;
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    pub(crate) fn store_url(&self) -> Option<&str> {
        self.data.as_ref()?.store_url.as_deref()
    }

    pub(crate) fn has_store_offer_key(&self, key: &str) -> bool {
        self.store_offers.iter().any(|offer| offer.game.key == key)
    }

    pub(crate) fn store_offer_game(&self, key: &str) -> Option<&LibraryGame> {
        self.store_offers
            .iter()
            .find(|offer| offer.game.key == key)
            .map(|offer| &offer.game)
    }

    pub(crate) fn update_compatibility(&mut self, launcher: &Launcher, cx: &mut Context<Self>) {
        let show_compat = launcher.show_linux_compatibility();
        let status = launcher
            .compatibility
            .status(&self.game, &self.game.title, show_compat);
        let mut changed = status != self.compatibility;
        self.compatibility = status;
        changed |= self.sync_proton_reviews(show_compat, cx);
        for offer in &mut self.store_offers {
            let tier = launcher.compatibility.steam_tier(&offer.game);
            let refined = self.backend.refine_store_eligibility(offer, tier);
            if refined != offer.eligibility {
                offer.eligibility = refined;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn update_play_button(&mut self, launcher: &Launcher, cx: &mut Context<Self>) {
        let play_button = launcher.play_button(&self.game.key);
        let offer_play_buttons: HashMap<_, _> = self
            .store_offers
            .iter()
            .filter_map(|offer| {
                launcher
                    .play_button(&offer.game.key)
                    .map(|button| (offer.game.key.clone(), button))
            })
            .collect();
        if self.play_button != play_button || self.offer_play_buttons != offer_play_buttons {
            self.play_button = play_button;
            self.offer_play_buttons = offer_play_buttons;
            cx.notify();
        }
    }

    pub fn library_changed(&mut self, launcher: &Launcher, cx: &mut Context<Self>) {
        if let Some(game) = launcher
            .games
            .iter()
            .find(|g| g.source.key == self.game.key)
        {
            self.game = merge_store_game(&self.game, &game.source);
            self.game.title.clone_from(&game.title);
        }
        for offer in &mut self.store_offers {
            if let Some(updated) = find_library_match(&launcher.games, &offer.game) {
                offer.game = merge_store_game(&offer.game, updated);
                offer.owned_on_store = offer.game.in_library && !offer.game.game_pass_only;
            }
        }
        self.download_progress = launcher.download_operations.get(&self.game.key).cloned();
        self.offer_downloads = self
            .store_offers
            .iter()
            .filter_map(|offer| {
                launcher
                    .download_operations
                    .get(&offer.game.key)
                    .cloned()
                    .map(|progress| (offer.game.key.clone(), progress))
            })
            .collect();
        self.update_play_button(launcher, cx);
        self.update_compatibility(launcher, cx);
        cx.notify();
    }

    pub(crate) fn clear_pad_focus(&mut self) {
        self.pad_focus = None;
    }

    fn details_action_kinds(&self) -> Vec<&'static str> {
        if self.mod_context.is_some() {
            return vec!["mod-toggle", "mod-page"];
        }
        let mut kinds = Vec::new();
        let installed_here = raesir_backend::catalog::local(&self.game.installations);
        let playable = installed_here && self.game.launch.is_some();
        let installable = raesir_backend::actions::can_install(&self.game);
        let working = self
            .download_progress
            .as_ref()
            .is_some_and(|p| self.play_button.is_none() && crate::downloads::has_primary_action(p));
        if self.play_button.is_some_and(PlayButton::can_quit) {
            kinds.push("quit");
        } else if working {
            kinds.push("download");
        } else if playable {
            kinds.push("launch");
        } else if installable {
            kinds.push("install");
        }
        if playable
            && (self.game.modded_launch
                || self.game.mods.as_ref().is_some_and(|m| m.launchable))
            && !working
            && self.play_button.is_none()
        {
            kinds.push("launch-modded");
        }
        kinds.extend(self.setup_links().into_iter().map(|(kind, _, _)| kind));
        if self.install_folder().is_some() {
            kinds.push("folder");
        }
        if self.can_uninstall() {
            kinds.push("uninstall");
        }
        kinds.push("menu");
        if self.has_store_page() {
            kinds.push("store");
        }
        kinds
    }

    fn scroll_by(&mut self, delta: f64, window: &mut Window, cx: &mut Context<Self>) {
        let current = -f32::from(self.scroll.offset().y) as f64;
        let max = f32::from(self.scroll.max_offset().y) as f64;
        if !self.wheel.active() {
            self.wheel.reset(current);
        }
        self.wheel.push(delta, Instant::now(), max);
        self.schedule(window, cx);
    }

    fn details_sections(&self) -> Vec<DetailsPadFocus> {
        let mut sections = Vec::new();
        if !self.details_action_kinds().is_empty() {
            sections.push(DetailsPadFocus::Action(0));
        }
        if self
            .stats
            .as_ref()
            .is_some_and(|s| !s.achievements.is_empty())
        {
            sections.push(DetailsPadFocus::Achievements);
        }
        if let Some(data) = &self.data {
            sections.push(DetailsPadFocus::About);
            if !data.media.is_empty() {
                sections.push(DetailsPadFocus::Media);
            }
            sections.push(DetailsPadFocus::ReviewFilter(0));
        }
        sections
    }

    pub(crate) fn on_pad(
        &mut self,
        pad: crate::gamepad::Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DetailsPadOutcome {
        use crate::gamepad::Pad;
        if self.extras.personal_open {
            if pad == Pad::B {
                self.dismiss_personal(window, cx);
            }
            return DetailsPadOutcome::Handled;
        }
        if self.achievements_open {
            match pad {
                Pad::B => {
                    self.close_achievements(window, cx);
                }
                Pad::X => {
                    self.hidden_achievements_expanded = !self.hidden_achievements_expanded;
                    cx.notify();
                }
                Pad::Up | Pad::ScrollUp => {
                    let top = self.achievement_rows.logical_scroll_top().item_ix;
                    self.achievement_rows.scroll_to_reveal_item(top.saturating_sub(1));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let top = self.achievement_rows.logical_scroll_top().item_ix;
                    let max = self.achievement_rows.item_count().saturating_sub(1);
                    self.achievement_rows.scroll_to_reveal_item((top + 1).min(max));
                    cx.notify();
                }
                _ => {}
            }
            return DetailsPadOutcome::Handled;
        }

        if let Some((kind, active)) = self.filter_menu {
            let count = self.review_options(kind).len().max(1);
            match pad {
                Pad::Up => {
                    let next = (active + count - 1) % count;
                    self.filter_menu = Some((kind, next));
                    self.review_state.menu_scroll.scroll_to_item(next);
                    cx.notify();
                }
                Pad::Down => {
                    let next = (active + 1) % count;
                    self.filter_menu = Some((kind, next));
                    self.review_state.menu_scroll.scroll_to_item(next);
                    cx.notify();
                }
                Pad::A => {
                    self.select_filter(kind, active, window, cx);
                }
                Pad::B => {
                    self.close_filter(window, cx);
                }
                _ => {}
            }
            return DetailsPadOutcome::Handled;
        }

        if let Some(player) = self.player.clone() {
            match pad {
                Pad::A => {
                    player.update(cx, |p, _| p.toggle_pause());
                    return DetailsPadOutcome::Handled;
                }
                Pad::Left => {
                    player.update(cx, |p, _| p.seek_by(-10.));
                    return DetailsPadOutcome::Handled;
                }
                Pad::Right => {
                    player.update(cx, |p, _| p.seek_by(10.));
                    return DetailsPadOutcome::Handled;
                }
                Pad::X => {
                    player.update(cx, |p, _| p.toggle_mute());
                    return DetailsPadOutcome::Handled;
                }
                Pad::Y => {
                    player.update(cx, |p, cx| p.toggle_fullscreen(window, cx));
                    return DetailsPadOutcome::Handled;
                }
                Pad::B => {
                    if self.exit_fullscreen(window, cx) {
                        return DetailsPadOutcome::Handled;
                    }
                    self.player = None;
                    self.player_events = None;
                    cx.notify();
                    return DetailsPadOutcome::Handled;
                }
                _ => {}
            }
        }

        match pad {
            Pad::ScrollUp => {
                self.scroll_by(-220., window, cx);
                return DetailsPadOutcome::Handled;
            }
            Pad::ScrollDown => {
                self.scroll_by(220., window, cx);
                return DetailsPadOutcome::Handled;
            }
            Pad::B => {
                if let Some(context) = &self.mod_context
                    && let Some(browser) = context.browser.upgrade()
                {
                    browser.update(cx, |b, cx| b.close_mod_details(window, cx));
                    return DetailsPadOutcome::Handled;
                }
                return DetailsPadOutcome::Close;
            }
            _ => {}
        }

        let sections = self.details_sections();
        let current = self.pad_focus.unwrap_or_else(|| {
            sections.first().copied().unwrap_or(DetailsPadFocus::Action(0))
        });
        let section_index = sections
            .iter()
            .position(|s| std::mem::discriminant(s) == std::mem::discriminant(&current))
            .unwrap_or(0);

        match pad {
            Pad::LB => {
                self.step_lower_tab(-1, window, cx);
            }
            Pad::RB => {
                self.step_lower_tab(1, window, cx);
            }
            Pad::LT => {
                self.scroll_by(-380., window, cx);
                cx.notify();
            }
            Pad::RT => {
                self.scroll_by(380., window, cx);
                cx.notify();
            }
            Pad::Up => {
                if section_index > 0 {
                    let next = sections[section_index - 1];
                    self.pad_focus = Some(next);
                    self.reveal_section(next, window, cx);
                } else {
                    self.pad_focus = Some(current);
                    self.scroll_by(-220., window, cx);
                }
                cx.notify();
            }
            Pad::Down => {
                if section_index + 1 < sections.len() {
                    let next = sections[section_index + 1];
                    self.pad_focus = Some(next);
                    self.reveal_section(next, window, cx);
                } else {
                    self.pad_focus = Some(current);
                    self.scroll_by(240., window, cx);
                }
                cx.notify();
            }
            Pad::Left | Pad::Right => {
                let delta: isize = if pad == Pad::Left { -1 } else { 1 };
                match current {
                    DetailsPadFocus::Action(idx) => {
                        let count = self.details_action_kinds().len().max(1);
                        let next = (idx as isize + delta).rem_euclid(count as isize) as usize;
                        self.pad_focus = Some(DetailsPadFocus::Action(next));
                    }
                    DetailsPadFocus::Media => {
                        let count = self.data.as_ref().map_or(0, |d| d.media.len());
                        if count > 0 {
                            let next = (self.selected as isize + delta).rem_euclid(count as isize)
                                as usize;
                            self.select(next, cx);
                        }
                        self.pad_focus = Some(DetailsPadFocus::Media);
                    }
                    DetailsPadFocus::ReviewFilter(idx) => {
                        let full = self.review_state.show_proton || self.steam_reviews();
                        let count = if full { 6 } else { 2 };
                        let next = (idx as isize + delta).rem_euclid(count as isize) as usize;
                        self.pad_focus = Some(DetailsPadFocus::ReviewFilter(next));
                    }
                    other => {
                        self.pad_focus = Some(other);
                    }
                }
                cx.notify();
            }
            Pad::X => {
                if raesir_backend::mods::can_browse_mods(&self.game) {
                    return DetailsPadOutcome::OpenMods(self.game.key.clone());
                } else if matches!(current, DetailsPadFocus::ReviewFilter(_))
                    && self.has_proton_reviews()
                {
                    self.review_state.show_proton = !self.review_state.show_proton;
                    if self.review_state.show_proton && !self.review_state.proton.loaded {
                        self.request_proton_reviews(false, false, cx);
                    }
                    cx.notify();
                }
            }
            Pad::Y => {
                if matches!(current, DetailsPadFocus::ReviewFilter(_)) {
                    self.reviews_visible += 4;
                    cx.notify();
                } else if self
                    .stats
                    .as_ref()
                    .is_some_and(|s| !s.achievements.is_empty())
                {
                    self.open_achievements(window, cx);
                }
            }
            Pad::A => match current {
                DetailsPadFocus::Action(idx) => {
                    let kinds = self.details_action_kinds();
                    if let Some(&kind) = kinds.get(idx) {
                        if kind == "mod-toggle" {
                            if let Some(ctx) = &self.mod_context
                                && let Some(browser) = ctx.browser.upgrade()
                            {
                                let id = ctx.id.clone();
                                let installed = browser.read(cx).mod_status(&id).0;
                                browser.update(cx, |b, cx| {
                                    b.request_mod_change(id, installed, window, cx)
                                });
                            }
                        } else if kind == "mod-page" {
                            if let Some(raesir_backend::model::ActionTarget::Url { url }) =
                                self.game.store_page.as_ref().map(|a| &a.target)
                                && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none()
                            {
                                cx.open_url(url);
                            }
                        } else if kind == "menu" {
                            return DetailsPadOutcome::OpenMenu(
                                self.game.key.clone(),
                                self.menu_origin(window),
                            );
                        } else {
                            return DetailsPadOutcome::Action(self.game.key.clone(), kind);
                        }
                    }
                }
                DetailsPadFocus::Media => {
                    let is_video = self
                        .data
                        .as_ref()
                        .and_then(|d| d.media.get(self.selected))
                        .is_some_and(|m| m.video);
                    if is_video {
                        self.play(cx);
                    }
                }
                DetailsPadFocus::Achievements => {
                    self.open_achievements(window, cx);
                }
                DetailsPadFocus::About => {
                    self.about_expanded = !self.about_expanded;
                    cx.notify();
                }
                DetailsPadFocus::ReviewFilter(idx) => {
                    let full = self.review_state.show_proton || self.steam_reviews();
                    let kind = if full {
                        idx.min(5)
                    } else if idx == 0 {
                        0
                    } else {
                        3
                    };
                    let labels = self.review_options(kind);
                    let selected = self.review_state.selected()[kind]
                        .min(labels.len().saturating_sub(1));
                    self.filter_menu = Some((kind, selected));
                    self.review_state.menu_scroll.scroll_to_item(selected);
                    window.focus(&self.filter_focus, cx);
                    cx.notify();
                }
            },
            _ => {}
        }
        DetailsPadOutcome::Handled
    }

    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_menu = None;
        window.focus(&self.return_focus, cx);
        cx.notify();
    }
    pub fn update_cover(
        &mut self,
        key: &str,
        poster: Arc<RenderImage>,
        cx: &mut Context<Self>,
    ) {
        if self.game.key == key {
            self.set_poster(Some(poster));
            cx.notify();
        }
    }
    fn set_poster(&mut self, poster: Option<Arc<RenderImage>>) {
        if self.poster.as_ref().map(|image| image.id) == poster.as_ref().map(|image| image.id) {
            return;
        }
        self.poster_blur = poster.as_deref().and_then(crate::artwork::blurred_render);
        self.poster = poster;
    }

    fn header_image(&self) -> Option<Poster> {
        if let Some(poster) = &self.poster {
            return Some((poster.clone(), self.poster_blur.clone()));
        }
        let first = self.data.as_ref()?.first_screenshot()?;
        let original = first.poster_url();
        [&original, first.thumbnail_url()]
            .into_iter()
            .find_map(|url| {
                let image = self.images.get(url)?;
                Some((image.clone(), self.image_blurs.get(url).cloned()))
            })
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.load_extras(cx);
        let backend = self.backend.clone();
        let game = self.game.clone();
        // A page opened earlier this session renders on its first frame.
        let remembered = backend.remembered_details(&game);
        if let Some(data) = &remembered {
            self.data = Some(data.clone());
        }
        let needs_fetch = remembered
            .as_ref()
            .is_none_or(|data| !details_fresh(data, &game));
        self.loading = needs_fetch;
        self.enriching = needs_fetch && game.store != "emulated";
        self.task = Some(cx.spawn(async move |this, cx| {
            let cached = match remembered {
                Some(data) => Some(data),
                None => {
                    let cached = cx
                        .background_executor()
                        .spawn({
                            let backend = backend.clone();
                            let game = game.clone();
                            async move {
                                let data = backend.cached_details(&game)?;
                                Some(backend.remember_details(&game, data))
                            }
                        })
                        .await;
                    this.update(cx, |this, cx| {
                        if let Some(data) = &cached {
                            this.data = Some(data.clone());
                        }
                        let still_needs_fetch = cached
                            .as_ref()
                            .is_none_or(|data| !details_fresh(data, &this.game));
                        this.loading = still_needs_fetch;
                        this.enriching = still_needs_fetch && this.game.store != "emulated";
                        cx.notify();
                    })
                    .ok();
                    cached
                }
            };
            let fresh = cached
                .as_ref()
                .is_some_and(|data| details_fresh(data, &game));
            let needs_author_names = cached
                .as_ref()
                .and_then(|data| data.steam_reviews.as_ref())
                .is_some_and(|pages| pages.needs_author_names());
            if fresh {
                if needs_author_names {
                    let details = cx
                        .background_executor()
                        .spawn(async move {
                            let details = backend.refresh_cached_review_authors(&game)?;
                            Some(backend.remember_details(&game, details))
                        })
                        .await;
                    if let Some(details) = details {
                        this.update(cx, |this, cx| {
                            this.apply_review_author_names(&details);
                            this.data = Some(details);
                            cx.notify();
                        })
                        .ok();
                    }
                }
                return;
            }
            // Phase 1: fetch primary store metadata first so description, media,
            // and requirements render quickly without waiting for reviews or fallbacks.
            let core_result = cx
                .background_executor()
                .spawn({
                    let backend = backend.clone();
                    let game = game.clone();
                    async move { backend.details_core(&game) }
                })
                .await;
            let result = match core_result {
                Ok((core, parent)) => {
                    let preview = Arc::new(core.clone());
                    this.update(cx, |this, cx| {
                        this.loading = false;
                        this.apply_details(preview, cx);
                    })
                    .ok();
                    // Phase 2: fetch reviews, author names, and fallback metadata in background.
                    cx.background_executor()
                        .spawn(async move {
                            let data = backend.details_enrich(&game, core, parent)?;
                            Ok::<_, String>(backend.remember_details(&game, data))
                        })
                        .await
                }
                Err(_) => {
                    cx.background_executor()
                        .spawn(async move {
                            let data = backend.details(&game)?;
                            Ok::<_, String>(backend.remember_details(&game, data))
                        })
                        .await
                }
            };
            this.update(cx, |this, cx| {
                this.loading = false;
                this.enriching = false;
                match result {
                    Ok(data) => this.apply_details(data, cx),
                    Err(error) if this.data.is_none() => {
                        this.error = Some(error);
                        cx.notify();
                    }
                    Err(_) => cx.notify(),
                }
            })
            .ok();
        }));
        cx.notify();
    }
    pub fn refresh_local_media(&mut self, cx: &mut Context<Self>) {
        if let Some(existing) = &self.data {
            let mut updated = (**existing).clone();
            self.backend.attach_local_captures(&self.game.key, &mut updated);
            self.apply_details(Arc::new(updated), cx);
        }
    }

    fn apply_details(&mut self, data: Arc<Details>, cx: &mut Context<Self>) {
        let selected = self
            .data
            .as_ref()
            .and_then(|d| d.media.get(self.selected))
            .and_then(|media| data.media.iter().position(|m| m.url == media.url));
        self.selected = selected.unwrap_or(0);
        if selected.is_none() {
            self.player = None;
            self.player_events = None;
            self.fullscreen = false;
        }
        self.animations.clear();
        self.data = Some(data);
        cx.notify();
    }
    fn image(&mut self, url: &str, cx: &mut Context<Self>) {
        self.request_image(url, false, cx);
    }

    fn viewer_image(&mut self, url: &str, cx: &mut Context<Self>) {
        self.request_image(url, true, cx);
    }

    fn request_image(&mut self, url: &str, full_size: bool, cx: &mut Context<Self>) {
        if url.is_empty() || self.images.contains_key(url) {
            return;
        }
        if let Some(image) = self.backend.cached_achievement_icon(url) {
            self.images.insert(url.to_owned(), image);
            return;
        }
        if let Some((image, blurred)) = self.backend.remembered_media(&media_key(url, full_size)) {
            if let Some(blurred) = blurred {
                self.image_blurs.insert(url.to_owned(), blurred);
            }
            self.images.insert(url.to_owned(), image);
            return;
        }
        if self.pending.contains(url) || self.failed.contains(url) || self.pending.len() >= 3 {
            return;
        }
        let achievement = self
            .stats
            .as_ref()
            .is_some_and(|stats| stats.achievements.iter().any(|a| a.icon == url));
        let url = url.to_owned();
        self.pending.insert(url.clone());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let request = url.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if achievement {
                        return backend
                            .achievement_icon(&request, true)
                            .map(|image| (image, None));
                    }
                    let path = if full_size {
                        backend.detail_viewer_media(&request)?
                    } else {
                        backend.detail_media(&request)?
                    };
                    let image = image_codec::ImageReader::open(path)
                        .map_err(|e| e.to_string())?
                        .with_guessed_format()
                        .map_err(|e| e.to_string())?
                        .decode()
                        .map_err(|e| e.to_string())?
                        .thumbnail(1920, 1080);
                    let mut pixels = image.into_rgba8();
                    if pixels.pixels().all(|p| p[3] == 0) {
                        return Err("Empty media placeholder".into());
                    }
                    for p in pixels.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                    }
                    let image = Arc::new(RenderImage::new(vec![image_codec::Frame::new(pixels)]));
                    let blurred = crate::artwork::blurred_render(&image);
                    backend.remember_media(
                        media_key(&request, full_size),
                        (image.clone(), blurred.clone()),
                    );
                    Ok::<_, String>((image, blurred))
                })
                .await;
            this.update(cx, |this, cx| {
                this.pending.remove(&url);
                match result {
                    Ok((image, blurred)) => {
                        if let Some(blurred) = blurred {
                            this.image_blurs.insert(url.clone(), blurred);
                        }
                        this.images.insert(url, image);
                    }
                    Err(_) => {
                        this.failed.insert(url);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.player = None;
        self.player_events = None;
        cx.notify();
    }
    fn play(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self
            .data
            .as_ref()
            .and_then(|d| d.media.get(self.selected))
            .cloned()
        else {
            return;
        };
        if !media.video {
            return;
        }
        let player =
            cx.new(|cx| crate::video::Player::new(media.url, self.backend.cache.clone(), cx));
        self.player_events = Some(cx.subscribe(
            &player,
            |this, _, event: &crate::video::Fullscreen, cx| {
                this.fullscreen = event.0;
                cx.notify();
            },
        ));
        self.player = Some(player);
        cx.notify();
    }
    pub fn exit_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.fullscreen {
            return false;
        }
        if let Some(player) = &self.player {
            player.update(cx, |player, cx| {
                player.leave_fullscreen(window);
                cx.notify();
            });
        }
        self.fullscreen = false;
        cx.notify();
        true
    }
    fn scroll(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.playtime_open
            || self
                .owner
                .upgrade()
                .is_some_and(|owner| owner.read(cx).has_modal_open())
        {
            return;
        }
        if self.achievements_open {
            self.scroll_achievements(event, window, cx);
            return;
        }
        if self.has_extra_modal_open() {
            return;
        }
        if self.fullscreen {
            return;
        }
        if self.filter_menu.is_some() {
            cx.stop_propagation();
            return;
        }
        let delta = event.delta.pixel_delta(window.rem_size() * 2.5);
        if self.strip_bounds.get().contains(&event.position)
            && (event.modifiers.shift || delta.x != px(0.))
        {
            let x = if delta.x != px(0.) { delta.x } else { delta.y };
            let offset = self.media_scroll.offset().x + x;
            self.media_scroll.set_offset(point(
                offset.clamp(-self.media_scroll.max_offset().x, px(0.)),
                px(0.),
            ));
            self.wheel.reset(-f32::from(self.scroll.offset().y) as f64);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.modifiers.shift || delta.x.abs() > delta.y.abs() {
            cx.stop_propagation();
            return;
        }
        let ScrollDelta::Lines(lines) = event.delta else {
            self.wheel.reset(-f32::from(self.scroll.offset().y) as f64);
            return;
        };
        if lines.y == 0. || event.modifiers.control {
            return;
        }
        cx.stop_propagation();
        if !self.wheel.active() {
            self.wheel.reset(-f32::from(self.scroll.offset().y) as f64);
        }
        self.wheel.push(
            -lines.y as f64 * f32::from(window.rem_size()) as f64 * 2.5,
            Instant::now(),
            f32::from(self.scroll.max_offset().y) as f64,
        );
        self.schedule(window, cx);
    }
    fn schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frame_pending || !self.wheel.active() {
            return;
        }
        self.frame_pending = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.frame_pending = false;
            let offset = window.pixel_snap(px(-this.wheel.sample(Instant::now()) as f32));
            this.scroll.set_offset(point(px(0.), offset));
            cx.notify();
            this.schedule(window, cx);
        });
    }
    fn scroll_to_reviews(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reviews = self.reviews_bounds.get();
        let viewport = self.scroll_bounds.get();
        if reviews.size.height <= px(0.) || viewport.size.height <= px(0.) {
            return;
        }
        let delta = reviews.top() - viewport.top() - window.rem_size() * SECTION_TOP_MARGIN;
        self.glide_by(delta, window, cx);
    }

    fn reveal_section(
        &mut self,
        section: DetailsPadFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = match section {
            DetailsPadFocus::Action(_) => return self.glide_by(self.scroll.offset().y, window, cx),
            DetailsPadFocus::Achievements => &self.achievements_bounds,
            DetailsPadFocus::About => &self.about_bounds,
            DetailsPadFocus::Media => &self.media_bounds,
            DetailsPadFocus::ReviewFilter(_) => &self.reviews_bounds,
        };
        let delta = reveal_delta(bounds.get(), self.scroll_bounds.get(), window.rem_size());
        self.glide_by(delta, window, cx);
    }

    fn glide_by(&mut self, delta: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let current = -f32::from(self.scroll.offset().y) as f64;
        let max = f32::from(self.scroll.max_offset().y) as f64;
        self.wheel.reset(current);
        self.wheel.push(f32::from(delta) as f64, Instant::now(), max);
        self.schedule(window, cx);
    }
    fn gallery(
        &mut self,
        data: &Details,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(media) = data.media.get(self.selected) else {
            return panel()
                .self_start()
                .child(muted(
                    "No trailers or screenshots supplied for this edition.",
                ))
                .into_any_element();
        };
        let url = media.poster_url();
        let thumbnail = media.thumbnail_url();
        self.viewer_image(&url, cx);
        let first = (-f32::from(self.media_scroll.offset().x)
            / (f32::from(window.rem_size()) * 7.6)) as usize;
        for item in data.media.iter().skip(first).take(12) {
            self.image(item.thumbnail_url(), cx);
        }
        let image = self
            .images
            .get(&url)
            .or_else(|| {
                self.failed
                    .contains(&url)
                    .then(|| self.images.get(thumbnail))
                    .flatten()
            })
            .cloned();
        let waiting = image.is_none()
            && [url.as_str(), thumbnail]
                .iter()
                .any(|&url| !url.is_empty() && !self.failed.contains(url));
        let blurred = self
            .image_blurs
            .get(&url)
            .or_else(|| self.image_blurs.get(thumbnail))
            .cloned();
        let count = data.media.len();
        if count == 1 {
            self.strip_bounds.set(Bounds::default());
        }
        let previous = (self.selected + count - 1) % count;
        let next = (self.selected + 1) % count;
        let viewer = gallery_frame()
            .when_some(image, |d, image| d.child(image_layers(image, blurred, 1.2)))
            .when(waiting, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(pill().p(rems(1.)).child(spinner("preview-loading", 2.))),
                )
            })
            .when(media.video && self.player.is_none() && !waiting, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            action_button("play-trailer", "play", "Play trailer")
                                .size(rems(3.5))
                                .on_click(cx.listener(|this, _, _, cx| this.play(cx))),
                        ),
                )
            })
            .when_some(
                self.player.clone().filter(|_| !self.fullscreen),
                |d, player| d.child(player),
            );
        let media_focused = self.pad_focus == Some(DetailsPadFocus::Media);
        let strip_bounds = self.strip_bounds.clone();
        div()
            .flex()
            .flex_col()
            .gap(rems(0.9))
            .child(
                div()
                    .relative()
                    .rounded(rems(1.1))
                    .map(|d| section_outline(d, media_focused))
                    .child(viewer)
                    .when(count > 1, |d| {
                d.child(
                    action_button("media-previous", "back", "Previous media")
                        .absolute()
                        .left(rems(-3.25))
                        .top(relative(0.5))
                        .mt(rems(-1.3))
                        .on_click(cx.listener(move |this, _, _, cx| this.select(previous, cx))),
                )
                .child(
                    action_button("media-next", "next", "Next media")
                        .absolute()
                        .right(rems(-3.25))
                        .top(relative(0.5))
                        .mt(rems(-1.3))
                        .on_click(cx.listener(move |this, _, _, cx| this.select(next, cx))),
                )
            }))
            .when(count > 1, |d| {
                d.child(
                    div()
                        .id("media-strip")
                        .flex()
                        .gap(rems(0.6))
                        .w_full()
                        .h(rems(4.))
                        .flex_none()
                        .overflow_x_scroll()
                        .track_scroll(&self.media_scroll)
                        .on_prepaint(move |paint, _, _| strip_bounds.set(paint.bounds))
                        .child(div().flex().flex_none().mx_auto().gap(rems(0.6)).children(
                            data.media.iter().enumerate().map(|(i, item)| {
                                let url = item.thumbnail_url();
                                div()
                                    .id(("media-thumb", i))
                                    .w(rems(7.))
                                    .h(rems(4.))
                                    .flex_none()
                                    .relative()
                                    .rounded(rems(0.7))
                                    .bg(rgba(0x101010b3))
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .opacity(if i == self.selected { 1. } else { 0.65 })
                                    .hover(|s| s.opacity(1.))
                                    .when_some(self.images.get(url).cloned(), |d, image| {
                                        let blurred = self.image_blurs.get(url).cloned();
                                        d.child(image_layers(image, blurred, 0.7))
                                    })
                                    .when(item.video, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    div()
                                                        .rounded_full()
                                                        .p(rems(0.3))
                                                        .bg(rgba(0xe6f3eaf0))
                                                        .child(icon("play").size(rems(1.))),
                                                ),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| this.select(i, cx)))
                            }),
                        )),
                )
            })
            .into_any_element()
    }
}
impl DetailsPage {
    pub(crate) fn set_store_claim_pending(
        &mut self,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.pending_store_offer != key {
            self.pending_store_offer = key;
            cx.notify();
        }
    }

    pub(crate) fn sync_store_capabilities(
        &mut self,
        steam_claim_available: bool,
        epic_v2_checkout_available: bool,
        cx: &mut Context<Self>,
    ) {
        if self.steam_claim_available != steam_claim_available
            || self.epic_v2_checkout_available != epic_v2_checkout_available
        {
            self.steam_claim_available = steam_claim_available;
            self.epic_v2_checkout_available = epic_v2_checkout_available;
            cx.notify();
        }
    }

    pub(crate) fn sync_from_games(
        &mut self,
        games: &[crate::Game],
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if let Some(updated) = find_library_match(games, &self.game) {
            self.game = merge_store_game(&self.game, updated);
            changed = true;
        }
        for offer in &mut self.store_offers {
            if let Some(updated) = find_library_match(games, &offer.game) {
                offer.game = merge_store_game(&offer.game, updated);
                offer.owned_on_store = offer.game.in_library && !offer.game.game_pass_only;
                changed = true;
            } else if offer.owned_on_store {
                offer.owned_on_store = false;
                offer.game.in_library = false;
                offer.game.install = None;
                offer.game.launch = None;
                offer.game.uninstall = None;
                offer.game.installations.clear();
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn mark_store_offer_owned(
        &mut self,
        offer_key: &str,
        updated_game: Option<&LibraryGame>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for offer in &mut self.store_offers {
            if offer.game.key == offer_key {
                offer.owned_on_store = true;
                if let Some(game) = updated_game {
                    offer.game = merge_store_game(&offer.game, game);
                } else {
                    offer.game.in_library = true;
                }
                offer.eligibility = raesir_backend::store_search::PurchaseEligibility {
                    verdict: raesir_backend::store_search::EligibilityVerdict::AlreadyOwned,
                    headline: format!(
                        "Owned on {}",
                        raesir_backend::store_search::store_display_name(&offer.game.store)
                    ),
                    detail: "Already in your library on this platform.".into(),
                    can_purchase: false,
                };
                changed = true;
            }
        }
        if self.game.key == offer_key {
            if let Some(game) = updated_game {
                self.game = merge_store_game(&self.game, game);
            } else {
                self.game.in_library = true;
            }
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn store_offer_cards(&self, info: Option<&Details>) -> Option<Div> {
        use raesir_backend::store_search::EligibilityVerdict::*;
        (!self.store_offers.is_empty()).then(|| {
            let action_col_width = (self.store_offers.len() > 1).then(|| {
                self.store_offers
                    .iter()
                    .map(|offer| {
                        let unavailable =
                            matches!(offer.eligibility.verdict, Incompatible | Unavailable);
                        let is_free = offer.price.as_ref().is_some_and(|p| p.is_free);
                        let owned_action = owned_offer_action(
                            offer,
                            self.offer_play_buttons.get(&offer.game.key).copied(),
                            self.offer_downloads.get(&offer.game.key),
                        );
                        let steam_free = offer.game.store == "steam"
                            && !offer.owned_on_store
                            && !unavailable
                            && is_free
                            && self.steam_claim_available
                            && offer.game.id.parse::<u32>().is_ok();
                        let epic_direct = offer.game.store == "epic_v2"
                            && !offer.owned_on_store
                            && !unavailable
                            && self.epic_v2_checkout_available
                            && offer.epic_namespace.is_some();
                        if let Some(action) = owned_action {
                            match action {
                                OwnedOfferAction::Download { label, .. } => {
                                    5.2_f32 + label.chars().count() as f32 * 0.62
                                }
                                OwnedOfferAction::PlayButton(button) => {
                                    5.2_f32 + button.label().chars().count() as f32 * 0.62
                                }
                                OwnedOfferAction::Install { .. } => 8.4_f32,
                                OwnedOfferAction::Play => 7.4_f32,
                            }
                        } else if steam_free {
                            12.6_f32
                        } else if epic_direct {
                            8.4_f32
                        } else {
                            let store_name =
                                raesir_backend::store_search::store_display_name(&offer.game.store);
                            7.8_f32 + store_name.chars().count() as f32 * 0.62
                        }
                    })
                    .fold(0.0_f32, f32::max)
            });
            div()
                .flex()
                .flex_col()
                .gap(rems(0.55))
                .w_full()
                .children(self.store_offers.iter().enumerate().map(|(idx, offer)| {
                    let store_name =
                        raesir_backend::store_search::store_display_name(&offer.game.store);
                    let store_icon = client_icon(&offer.game.client, &offer.game.store);
                    let unavailable =
                        matches!(offer.eligibility.verdict, Incompatible | Unavailable);
                    let is_free = offer.price.as_ref().is_some_and(|p| p.is_free);
                    let (label, label_color) = if offer.owned_on_store {
                        (format!("Owned on {store_name}"), rgb(0x9ff4bc))
                    } else if unavailable {
                        (
                            format!("{} · {store_name}", offer.eligibility.headline),
                            rgb(0xff9c9c),
                        )
                    } else if is_free {
                        (format!("Get on {store_name}"), rgb(0xf0f8f3))
                    } else {
                        (format!("Buy on {store_name}"), rgb(0xf0f8f3))
                    };
                    let buy_url = match offer.game.store_page.as_ref().map(|a| &a.target) {
                        Some(raesir_backend::model::ActionTarget::Url { url }) => Some(url.clone()),
                        _ => (offer.game.key == self.game.key)
                            .then(|| info.and_then(|v| v.store_url.clone()))
                            .flatten(),
                    };
                    let is_pending =
                        self.pending_store_offer.as_deref() == Some(offer.game.key.as_str());
                    let any_pending = self.pending_store_offer.is_some();
                    let owned_action = owned_offer_action(
                        offer,
                        self.offer_play_buttons.get(&offer.game.key).copied(),
                        self.offer_downloads.get(&offer.game.key),
                    );
                    let steam_free_appid = (offer.game.store == "steam"
                        && !offer.owned_on_store
                        && !unavailable
                        && is_free
                        && self.steam_claim_available)
                        .then(|| offer.game.id.parse::<u32>().ok())
                        .flatten();
                    let epic_v2_ns = (offer.game.store == "epic_v2"
                        && !offer.owned_on_store
                        && !unavailable
                        && self.epic_v2_checkout_available)
                        .then(|| offer.epic_namespace.clone())
                        .flatten();
                    let has_direct_action = owned_action.is_some()
                        || steam_free_appid.is_some()
                        || epic_v2_ns.is_some();
                    let primary_view = !offer.owned_on_store && !unavailable && !has_direct_action;
                    let tip = format!(
                        "{}\n{}",
                        offer.eligibility.headline, offer.eligibility.detail
                    );
                    let price_meta = offer.price.as_ref().map(|p| {
                        (
                            p.discount_percent.map(|pct| format!("-{pct}%")),
                            p.original.clone(),
                            p.formatted.clone(),
                        )
                    });
                    let offer_key = offer.game.key.clone();
                    let offer_title = offer.game.title.clone();
                    let offer_id = offer.game.id.clone();
                    let owner = self.owner.clone();
                    div()
                        .id(("details-store-offer", idx))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.9))
                        .px(rems(1.25))
                        .py(rems(0.75))
                        .rounded(rems(1.2))
                        .bg(rgba(0x1c1c1cb3))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.65))
                                .min_w_0()
                                .child(icon(store_icon))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(label_color)
                                        .child(label),
                                )
                                .when(offer.game.game_pass, |d| {
                                    d.child(icon("game-pass").size(rems(1.3)))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(rems(0.85))
                                .when_some(price_meta, |d, (discount, original, current)| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(rems(0.5))
                                            .when_some(discount, |d, pct| {
                                                d.child(
                                                    div()
                                                        .px(rems(0.5))
                                                        .py(rems(0.18))
                                                        .rounded_full()
                                                        .bg(rgba(0xffffff1a))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xf0f8f3))
                                                        .child(pct),
                                                )
                                            })
                                            .when_some(original, |d, orig| {
                                                d.child(
                                                    div()
                                                        .text_color(rgb(0x9fb2a8))
                                                        .line_through()
                                                        .child(orig),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xf0f8f3))
                                                    .child(current),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_end()
                                        .gap(rems(0.55))
                                        .when_some(action_col_width, |d, w| d.min_w(rems(w)))
                                        .when_some(owned_action, |d, action| {
                                            let act_owner = owner.clone();
                                            let act_key = offer_key.clone();
                                            let (text, tip, clickable, kind) = match action {
                                                OwnedOfferAction::PlayButton(button) => (
                                                    button.label().into_owned(),
                                                    button.tooltip().to_owned(),
                                                    button.can_quit(),
                                                    Some("quit"),
                                                ),
                                                OwnedOfferAction::Download { label, tip } => {
                                                    (label, tip, true, None)
                                                }
                                                OwnedOfferAction::Play => (
                                                    "Play".into(),
                                                    format!("Play on {store_name}"),
                                                    true,
                                                    Some("launch"),
                                                ),
                                                OwnedOfferAction::Install { tip } => (
                                                    "Install".into(),
                                                    if tip == "Install" {
                                                        format!("Install on {store_name}")
                                                    } else {
                                                        tip
                                                    },
                                                    true,
                                                    Some("install"),
                                                ),
                                            };
                                            d.child(
                                                primary_button(("details-owned-action", idx), text)
                                                    .tooltip(move |_, cx| {
                                                        cx.new(|_| Tooltip(tip.clone())).into()
                                                    })
                                                    .when(clickable, |d| {
                                                        d
                                                            .on_click(move |_, _, cx| {
                                                                act_owner
                                                                    .update(cx, |this, cx| {
                                                                        if let Some(kind) = kind {
                                                                            this.action(
                                                                                act_key.clone(),
                                                                                kind,
                                                                                cx,
                                                                            );
                                                                        } else {
                                                                            this.primary_download_action(
                                                                                &act_key,
                                                                                cx,
                                                                            );
                                                                        }
                                                                    })
                                                                    .ok();
                                                            })
                                                    })
                                                    .when(!clickable, |d| d.opacity(0.65)),
                                            )
                                        })
                                        .when_some(steam_free_appid, |d, appid| {
                                            let add_owner = owner.clone();
                                            let add_key = offer_key.clone();
                                            let add_title = offer_title.clone();
                                            d.child(
                                                primary_button(("details-steam-claim", idx), if is_pending {
                                                        "Adding…"
                                                    } else {
                                                        "Add to library"
                                                    })
                                                    .when(!any_pending, |d| {
                                                        d
                                                            .on_click(move |_, _, cx| {
                                                                add_owner
                                                                    .update(cx, |this, cx| {
                                                                        this.claim_steam_free(
                                                                            add_key.clone(),
                                                                            appid,
                                                                            false,
                                                                            add_title.clone(),
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .ok();
                                                            })
                                                    })
                                                    .when(any_pending, |d| d.opacity(0.6)),
                                            )
                                        })
                                        .when_some(epic_v2_ns, |d, namespace| {
                                            let buy_owner = owner.clone();
                                            let buy_key = offer_key.clone();
                                            let buy_title = offer_title.clone();
                                            let buy_id = offer_id.clone();
                                            let action_label = if is_pending {
                                                "Checkout…"
                                            } else if is_free {
                                                "Get"
                                            } else {
                                                "Buy"
                                            };
                                            d.child(
                                                primary_button(("details-epic-checkout", idx), action_label)
                                                    .when(!any_pending, |d| {
                                                        d
                                                            .on_click(move |_, _, cx| {
                                                                buy_owner
                                                                    .update(cx, |this, cx| {
                                                                        this.checkout_epic_v2(
                                                                            buy_key.clone(),
                                                                            namespace.clone(),
                                                                            buy_id.clone(),
                                                                            buy_title.clone(),
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .ok();
                                                            })
                                                    })
                                                    .when(any_pending, |d| d.opacity(0.6)),
                                            )
                                        })
                                        .when_some(buy_url, |d, url| {
                                            if has_direct_action {
                                                let store_tip = format!("View on {store_name}");
                                                d.child(
                                                    div()
                                                        .id(("details-view-store", idx))
                                                        .size(rems(2.35))
                                                        .rounded_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .bg(rgba(0xffffff1a))
                                                        .hover(|s| s.bg(rgba(0xffffff2c)))
                                                        .child(
                                                            icon("store").text_color(rgb(0xf0f8f3)),
                                                        )
                                                        .tooltip(move |_, cx| {
                                                            cx.new(|_| Tooltip(store_tip.clone()))
                                                                .into()
                                                        })
                                                        .on_click(move |_, _, cx| {
                                                            if std::env::var_os(
                                                                "RAESIR_DISABLE_ACTIONS",
                                                            )
                                                            .is_none()
                                                            {
                                                                cx.open_url(&url);
                                                            }
                                                        }),
                                                )
                                            } else {
                                                let store_label = format!("View on {store_name}");
                                                d.child(
                                                    if primary_view {
                                                        primary_button(("details-view-store", idx), store_label)
                                                    } else {
                                                        secondary_button(("details-view-store", idx), store_label)
                                                    }
                                                        .on_click(move |_, _, cx| {
                                                            if std::env::var_os(
                                                                "RAESIR_DISABLE_ACTIONS",
                                                            )
                                                            .is_none()
                                                            {
                                                                cx.open_url(&url);
                                                            }
                                                        }),
                                                )
                                            }
                                        }),
                                ),
                        )
                }))
        })
    }
}

impl Drop for DetailsPage {
    fn drop(&mut self) {
        for cancel in self.compat_pending.values() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for DetailsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.cleanup_registered {
            cx.on_release_in(window, |this, window, _| {
                for image in this
                    .images
                    .drain()
                    .chain(this.image_blurs.drain())
                    .chain(this.compat_cards.drain())
                    .chain(this.extras.capture_images.drain())
                    .map(|(_, image)| image)
                    .chain(this.extras.active_capture_image.take())
                    .chain(this.poster_blur.take())
                    .chain(this.hero_image.take())
                    .chain(this.hero_logo.take())
                {
                    let _ = window.drop_image(image);
                }
                this.compat_tilt.drop_all(window);
            })
            .detach();
            self.cleanup_registered = true;
        }
        self.compat_tilt.release_textures(window);
        let owner = self.owner.clone();
        let mod_back = self
            .mod_context
            .as_ref()
            .map(|context| context.browser.clone());
        let pad_family = self
            .owner
            .upgrade()
            .filter(|o| o.read(cx).console_mode || o.read(cx).desktop_pad.visible)
            .map(|o| o.read(cx).gamepad_family);
        let console_mode_back = self
            .owner
            .upgrade()
            .is_some_and(|o| o.read(cx).console_mode);
        let back = header::back_button("details-back")
            .when_some(pad_family, |d, fam| {
                d.child(crate::console::glyphs::glyph_badge(
                    fam,
                    crate::gamepad::Pad::B,
                ))
            })
            .when(!console_mode_back || mod_back.is_some(), |d| {
                d.child(if mod_back.is_some() {
                    "Mods"
                } else if !self.store_offers.is_empty() {
                    "Store"
                } else {
                    "Library"
                })
            })
            .on_click(move |_, window, cx| {
                if let Some(browser) = &mod_back {
                    browser
                        .update(cx, |browser, cx| browser.close_mod_details(window, cx))
                        .ok();
                    return;
                }
                owner
                    .update(cx, |this, cx| {
                        this.details = None;
                        cx.notify();
                    })
                    .ok();
            });
        let mut body = div()
            .flex()
            .flex_col()
            .gap(rems(1.25))
            .w_full()
            .max_w(rems(83.))
            .mx_auto()
            .pt(rems(5.3))
            .pb(rems(3.))
            .px(rems(3.5));
        let info = self.data.clone();
        if self.poster.is_none()
            && let Some(media) = info.as_ref().and_then(|info| info.first_screenshot())
        {
            let url = media.poster_url();
            self.image(&url, cx);
        }
        body = if self.mod_context.is_some() {
            body.child(self.mod_header(cx))
        } else {
            body.child(self.game_header(info.as_deref(), cx))
                .children(self.stats_block(cx).map(|block| {
                    measured("details-achievements", &self.achievements_bounds, block)
                }))
                .children(self.store_offer_cards(info.as_deref()))
        };
        if let Some(error) = &self.error {
            body = body.child(
                panel()
                    .child(heading(if self.data.is_some() {
                        "Showing saved information"
                    } else if self.mod_context.is_some() {
                        "Could not load mod details"
                    } else {
                        "Could not load game details"
                    }))
                    .child(muted(error.clone())),
            );
        }
        if info.is_none() && self.show_notes_and_captures() {
            body = body.child(self.notes_and_captures_panel(false, cx));
        }
        if let Some(data) = &info {
            let mod_loading =
                self.mod_context.is_some() && self.loading && data.mod_metadata.is_none();
            let description = if data.description.is_empty() {
                if self.mod_context.is_some() {
                    "No description supplied for this mod.".into()
                } else {
                    "No description supplied for this edition.".into()
                }
            } else {
                data.description.split_whitespace().collect::<Vec<_>>().join(" ")
            };
            let about = if self.about_expanded {
                self.description_content(data, cx).into_any_element()
            } else {
                paragraph(description)
                    .line_clamp(3)
                    .text_ellipsis()
                    .when(mod_loading, |d| d.min_h(rems(5.25)))
                    .max_h(rems(5.25))
                    .overflow_hidden()
                    .into_any_element()
            };
            if self.loading
                && (data.description.is_empty()
                    || (mod_loading
                        && matches!(data.description.as_str(), "Installed mod" | "Local mod")))
            {
                body = body.child(about_skeleton());
            } else {
                let about_focused = self.pad_focus == Some(DetailsPadFocus::About);
                body = body.child(measured("details-about", &self.about_bounds,
                    section_outline(panel(), about_focused)
                        .child(heading("About"))
                        .child(about)
                        .children(self.about_metadata(data))
                        .when(self.mod_context.is_none(), |d| {
                            d.children(game_header::credits(data))
                        })
                        .child(self.about_footer_actions(data, cx)),
                ));
            }
            if let Some(metadata) = data
                .mod_metadata
                .as_ref()
                .filter(|m| !m.requirements.is_empty() || !m.compatibility.is_empty())
            {
                body = body.child(self.mod_compatibility(metadata, window, cx));
            }
            let has_media = !data.media.is_empty();
            let has_notes = self.show_notes_and_captures();
            if has_media && has_notes {
                let gallery = self.gallery(data, window, cx);
                let notes = self.notes_and_captures_panel(true, cx);
                let gap = if data.media.len() > 1 { 4.5 } else { 1.25 };
                body = body.child(measured(
                    "details-media",
                    &self.media_bounds,
                    div()
                        .flex()
                        .items_start()
                        .gap(rems(gap))
                        .w_full()
                        .child(div().flex_1().min_w_0().child(gallery))
                        .child(div().w(rems(25.)).flex_none().child(notes)),
                ));
            } else if has_media {
                let gallery = self.gallery(data, window, cx);
                body = body.child(measured("details-media", &self.media_bounds, gallery));
            } else if has_notes {
                body = body.child(self.notes_and_captures_panel(false, cx));
            } else if mod_loading
                && !matches!(self.game.client.as_str(), "Thunderstore" | "Hexium")
            {
                body = body.child(gallery_skeleton());
            }
            if let Some(metadata) = &data.mod_metadata {
                if !metadata.changelog.is_empty() {
                    body = body.child(self.mod_posts("Changelog", &metadata.changelog));
                }
                if !metadata.comments.is_empty() {
                    body = body.child(self.mod_comments(&metadata.comments, cx));
                }
            }
            if self.mod_context.is_none() || !data.requirements.is_empty() {
                let pc_fit = (self.mod_context.is_none() && !data.requirements.is_empty())
                    .then(|| raesir_backend::hardware::evaluate_fit(&data.requirements))
                    .flatten();
                body =
                body.child(
                    panel()
                        .child(self.pc_fit_header(pc_fit.as_ref()))
                        .when(data.requirements.is_empty(), |d| {
                            d.child(muted("No system requirements supplied for this edition."))
                        })
                        .children(
                            data.requirements
                                .iter()
                                .filter(|r| !r.minimum.is_empty() || !r.recommended.is_empty())
                                .map(|r| {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.75))
                                        .when_some(
                                            r.platform
                                                .split_once(" - ")
                                                .map(|(_, label)| label.trim().to_owned()),
                                            |d, label| {
                                                d.child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(label),
                                                )
                                            },
                                        )
                                        .child(
                                            div().flex().gap(rems(1.5)).children(
                                                [
                                                    ("Minimum", &r.minimum),
                                                    ("Recommended", &r.recommended),
                                                ]
                                                .into_iter()
                                                .filter(|(_, text)| !text.is_empty())
                                                .map(|(label, text)| {
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(rems(0.5))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(rems(0.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .child(system_icon(&r.platform))
                                                                .child(label),
                                                        )
                                                        .child(paragraph(
                                                            raesir_backend::details::requirement_text(text),
                                                        ))
                                                }),
                                            ),
                                        )
                                }),
                        ),
                );
            }
            if self.mod_context.is_none() || !data.reviews.is_empty() {
                let reviews = self.reviews_content(Some(data), window, cx);
                body = body.child(measured("details-reviews", &self.reviews_bounds, reviews));
            } else {
                self.reviews_bounds.set(Bounds::default());
            }
        } else if self.loading {
            self.reviews_bounds.set(Bounds::default());
            body = body.child(content_skeleton());
        } else if self.has_proton_reviews() {
            let reviews = self.reviews_content(None, window, cx);
            body = body.child(measured("details-reviews", &self.reviews_bounds, reviews));
        } else {
            self.reviews_bounds.set(Bounds::default());
        }
        let dropdown = self.review_menu(window, cx);
        let personal = self.personal_popover(window, cx);
        let achievements = self.achievements_popup(cx);
        let specs_modal = self.specs_popup(cx);
        let capture_modal = self.capture_popup(cx);
        let playtime = self.playtime_popup(cx);
        let online_stats = self.online_stats_popup(cx);
        let owner = cx.weak_entity();
        let scroll_bounds = self.scroll_bounds.clone();
        let scroll_input = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && bounds.contains(&event.position) {
                        owner
                            .update(cx, |this, cx| this.scroll(event, window, cx))
                            .ok();
                    }
                })
            },
        )
        .absolute()
        .inset_0();
        let console_mode = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).console_mode);
        let hero_backdrop = self.hero_image.clone().map(|hero| {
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
                    linear_color_stop(rgba(0x000000cc), 0.),
                    linear_color_stop(rgba(0x00000024), 1.),
                )))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0x00000038), 0.),
                    linear_color_stop(rgba(0x000000ff), 1.),
                )))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(rems(13.))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(rgba(0x00000000), 0.),
                            linear_color_stop(rgba(0x000000ff), 1.),
                        )),
                )
        });
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(scroll_input)
            .child(
                div()
                    .id("details-scroll")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_prepaint(move |paint, _, _| scroll_bounds.set(paint.bounds))
                    .children(hero_backdrop)
                    .child(div().relative().w_full().child(body)),
            )
            .when(!self.fullscreen, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(rems(0.7))
                        .left(rems(1.1))
                        .right(rems(1.1))
                        .flex()
                        .justify_between()
                        .child(back)
                        .when(crate::client_titlebar(window) && !console_mode, |d| {
                            d.child(header::window_controls(
                                self.owner.clone(),
                                header::BUTTON_WIDTH,
                            ))
                        }),
                )
            })
            .child(dropdown)
            .children(personal)
            .child(achievements)
            .child(specs_modal)
            .child(capture_modal)
            .child(playtime)
            .child(online_stats)
            .when_some(
                self.player.clone().filter(|_| self.fullscreen),
                |d, player| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .occlude()
                            .bg(rgb(0x030907))
                            .child(player),
                    )
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{OwnedOfferAction, PlayButton, owned_offer_action, reveal_delta};
    use gpui::{Bounds, point, px, size};
    use raesir_backend::{
        catalog,
        model::{LibraryGame, Os},
        store_search::{EligibilityVerdict, PurchaseEligibility, StoreItem},
    };

    fn offer(game: LibraryGame, owned_on_store: bool) -> StoreItem {
        StoreItem {
            game,
            price: None,
            coming_soon: false,
            windows_supported: true,
            linux_native: false,
            owned_on_store,
            wishlisted: false,
            eligibility: PurchaseEligibility {
                verdict: EligibilityVerdict::AlreadyOwned,
                headline: "Owned".into(),
                detail: String::new(),
                can_purchase: false,
            },
            epic_namespace: None,
        }
    }

    #[test]
    fn revealing_a_section_scrolls_only_as_far_as_needed() {
        let area = |top: f32, height: f32| {
            Bounds::new(point(px(0.), px(top)), size(px(1000.), px(height)))
        };
        let reveal = |top, height| reveal_delta(area(top, height), area(0., 800.), px(16.));
        assert_eq!(reveal(200., 300.), px(0.));
        assert_eq!(reveal(700., 300.), px(216.));
        assert_eq!(reveal(700., 2000.), px(624.));
        assert_eq!(reveal(-400., 300.), px(-476.));
    }

    #[test]
    fn owned_offer_exposes_install_or_play_for_epic_v2() {
        let mut game = catalog::entry("epic_v2", "Samorost3", "Samorost 3", vec![], "epic_v2");
        game.in_library = true;
        game.client = "Epic v2".into();
        game.client_os.push(Os::host());
        game.install = Some(catalog::command(
            "Epic v2",
            "/fixture/EpicGamesLauncher.AppImage".into(),
            vec!["com.epicgames.launcher://apps/ns%3Aitem%3ASamorost3?action=installer".into()],
        ));
        assert_eq!(
            owned_offer_action(&offer(game.clone(), false), None, None),
            None
        );
        assert_eq!(
            owned_offer_action(&offer(game.clone(), true), None, None),
            Some(OwnedOfferAction::Install {
                tip: "Install".into()
            })
        );

        game.installations.push(raesir_backend::model::Installation {
            library: "epic_v2".into(),
            path: "/tmp/samorost3".into(),
            os: Os::host(),
            state: "installed".into(),
            last_seen: 0,
        });
        game.launch = Some(catalog::command(
            "Epic v2",
            "/fixture/EpicGamesLauncher.AppImage".into(),
            vec!["com.epicgames.launcher://apps/ns%3Aitem%3ASamorost3?action=launch".into()],
        ));
        assert_eq!(
            owned_offer_action(&offer(game.clone(), true), None, None),
            Some(OwnedOfferAction::Play)
        );
        assert_eq!(
            owned_offer_action(&offer(game, true), Some(PlayButton::Quit), None),
            Some(OwnedOfferAction::PlayButton(PlayButton::Quit))
        );
    }

    #[test]
    fn merge_store_game_does_not_resurrect_deleted_local_custom_cover() {
        let mut current = catalog::entry("epic", "abc", "Control", vec![], "epic");
        current.cover = Some("/tmp/nonexistent-raesir-deleted-cover-999999.png".into());
        let updated = catalog::entry("epic", "abc", "Control", vec![], "epic");
        let merged = super::merge_store_game(&current, &updated);
        assert!(merged.cover.is_none());

        let mut with_url = current.clone();
        with_url.cover = Some("https://cdn.example/cover.jpg".into());
        let merged_url = super::merge_store_game(&with_url, &updated);
        assert_eq!(
            merged_url.cover.as_deref(),
            Some("https://cdn.example/cover.jpg")
        );
    }
}
