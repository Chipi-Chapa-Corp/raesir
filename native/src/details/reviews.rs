use super::*;
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::details::{
    Review,
    reviews::{Page, Query, SteamReviews},
};
use raesir_backend::protondb::{self, reviews as proton};

const LANGUAGES: &[(&str, &str)] = &[
    ("English", "english"),
    ("All languages", "all"),
    ("Arabic", "arabic"),
    ("Bulgarian", "bulgarian"),
    ("Chinese (Simplified)", "schinese"),
    ("Chinese (Traditional)", "tchinese"),
    ("Czech", "czech"),
    ("Danish", "danish"),
    ("Dutch", "dutch"),
    ("Finnish", "finnish"),
    ("French", "french"),
    ("German", "german"),
    ("Greek", "greek"),
    ("Hungarian", "hungarian"),
    ("Indonesian", "indonesian"),
    ("Italian", "italian"),
    ("Japanese", "japanese"),
    ("Korean", "koreana"),
    ("Norwegian", "norwegian"),
    ("Polish", "polish"),
    ("Portuguese", "portuguese"),
    ("Portuguese (Brazil)", "brazilian"),
    ("Romanian", "romanian"),
    ("Russian", "russian"),
    ("Spanish (Spain)", "spanish"),
    ("Spanish (Latin America)", "latam"),
    ("Swedish", "swedish"),
    ("Thai", "thai"),
    ("Turkish", "turkish"),
    ("Ukrainian", "ukrainian"),
    ("Vietnamese", "vietnamese"),
];
fn options(kind: usize) -> Vec<&'static str> {
    match kind {
        0 => vec!["All reviews", "Positive", "Negative"],
        1 => vec!["All purchases", "Steam purchases", "Other purchases"],
        2 => LANGUAGES.iter().map(|(name, _)| *name).collect(),
        3 => vec![
            "All dates",
            "Past day",
            "Past week",
            "Past 30 days",
            "Past year",
            "Custom range",
        ],
        4 => vec![
            "Any playtime",
            "Up to 1 hour",
            "1–10 hours",
            "10–100 hours",
            "100+ hours",
            "Custom range",
        ],
        _ => vec![
            "Summary",
            "Most helpful",
            "Most recent",
            "Recently updated",
            "Funniest",
        ],
    }
}

pub(super) struct State {
    selected: [usize; 6],
    inputs: [Entity<EditableTextState>; 4],
    query: Query,
    pages: Option<SteamReviews>,
    loading: [bool; 2],
    errors: [Option<String>; 2],
    tasks: [Option<Task<()>>; 2],
    generation: u64,
    expanded: HashSet<String>,
    recent_visible: usize,
    pub(super) menu_scroll: ScrollHandle,
    pub(super) show_proton: bool,
    proton_available: bool,
    proton_check: Option<Task<()>>,
    pub(super) proton: ProtonState,
}

pub(super) struct ProtonState {
    page: proton::Page,
    pub(super) loaded: bool,
    task: Option<Task<()>>,
    error: Option<String>,
    range_error: Option<String>,
    selected: [usize; 6],
    visible: [usize; 2],
    dates: (u32, u32),
    playtime: (u32, u32),
    notes_only: bool,
    launch_options_only: bool,
}

struct ReviewColumn<'a> {
    reviews: Vec<&'a Review>,
    summary: String,
    loading: bool,
    error: Option<&'a str>,
    more: bool,
}

impl State {
    pub(super) fn selected(&self) -> &[usize; 6] {
        if self.show_proton {
            &self.proton.selected
        } else {
            &self.selected
        }
    }
    pub fn new(cx: &mut Context<DetailsPage>) -> Self {
        Self {
            selected: [0; 6],
            inputs: std::array::from_fn(|_| {
                cx.new(|cx| EditableTextState::new(StringStorage::default(), cx))
            }),
            query: Query::default(),
            pages: None,
            loading: [false; 2],
            errors: [None, None],
            tasks: [None, None],
            generation: 0,
            expanded: HashSet::new(),
            recent_visible: 4,
            menu_scroll: ScrollHandle::new(),
            show_proton: false,
            proton_available: false,
            proton_check: None,
            proton: ProtonState {
                page: proton::Page::default(),
                loaded: false,
                task: None,
                error: None,
                range_error: None,
                selected: [0; 6],
                visible: [4; 2],
                dates: (0, 0),
                playtime: (0, 0),
                notes_only: false,
                launch_options_only: false,
            },
        }
    }
}

impl DetailsPage {
    pub(super) fn apply_review_author_names(&mut self, details: &Details) {
        if let (Some(source), Some(target)) = (&details.steam_reviews, &mut self.review_state.pages)
        {
            raesir_backend::details::reviews::copy_author_names(source, &mut target.main.reviews);
            raesir_backend::details::reviews::copy_author_names(source, &mut target.recent.reviews);
        }
    }

    pub(super) fn has_proton_reviews(&self) -> bool {
        self.review_state.proton_available
    }

    pub(super) fn sync_proton_reviews(&mut self, enabled: bool, cx: &mut Context<Self>) -> bool {
        if enabled {
            if !self.review_state.proton_available && self.review_state.proton_check.is_none() {
                self.check_proton_reviews(cx);
            }
            false
        } else {
            let changed = self.review_state.show_proton || self.review_state.proton_available;
            self.review_state.show_proton = false;
            self.review_state.proton_available = false;
            self.review_state.proton_check = None;
            changed
        }
    }

    pub(super) fn check_proton_reviews(&mut self, cx: &mut Context<Self>) {
        let Some(id) = crate::compatibility::app_id(&self.game) else {
            return;
        };
        let cache = self.backend.cache.clone();
        self.review_state.proton_check = Some(cx.spawn(async move |this, cx| {
            let count = cx
                .background_executor()
                .spawn(async move { protondb::review_count(&cache, id) })
                .await;
            this.update(cx, |this, cx| {
                this.review_state.proton_available = count.is_some_and(|count| count > 0);
                this.review_state.proton_check = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn request_proton_reviews(
        &mut self,
        recent: bool,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.review_state.proton;
        if state.task.is_some() {
            return;
        }
        let page = if append { state.page.next } else { Some(1) };
        let (Some(id), Some(page)) = (crate::compatibility::app_id(&self.game), page) else {
            return;
        };
        let cache = self.backend.cache.clone();
        state.error = None;
        state.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { proton::fetch(&cache, id, page) })
                .await;
            this.update(cx, |this, cx| {
                let state = &mut this.review_state.proton;
                state.task = None;
                match result {
                    Ok(mut page) => {
                        if append {
                            let mut seen = state
                                .page
                                .reports
                                .iter()
                                .map(|r| r.review.id.clone())
                                .collect::<HashSet<_>>();
                            state.page.reports.extend(
                                page.reports
                                    .drain(..)
                                    .filter(|r| seen.insert(r.review.id.clone())),
                            );
                            page.reports = std::mem::take(&mut state.page.reports);
                            state.visible[usize::from(recent)] += 4;
                        }
                        state.page = page;
                        state.loaded = true;
                    }
                    Err(error) => state.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn steam_reviews(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(|d| d.steam_reviews.is_some())
    }
    pub(super) fn review_options(&self, kind: usize) -> Vec<&'static str> {
        if self.review_state.show_proton {
            match kind {
                1 => return vec!["All devices", "PC", "Steam Deck", "Chromebook"],
                2 => {
                    return vec![
                        "Any Proton",
                        "Official Proton",
                        "GE-Proton",
                        "Experimental",
                        "Native Linux",
                    ];
                }
                5 => return vec!["Summary", "Most recent"],
                _ => {}
            }
        }
        let mut labels = options(kind);
        if kind == 3 && !self.steam_reviews() && !self.review_state.show_proton {
            labels.truncate(5);
        }
        labels
    }
    pub(super) fn select_filter(
        &mut self,
        kind: usize,
        value: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_state.show_proton {
            self.review_state.proton.selected[kind] = value;
            self.review_state.proton.visible = [4; 2];
            self.close_filter(window, cx);
            if !matches!((kind, value), (3 | 4, 5)) {
                self.apply_review_filters(cx);
            }
            return;
        }
        self.review_state.selected[kind] = value;
        self.reviews_visible = 4;
        self.review_state.recent_visible = 4;
        self.close_filter(window, cx);
        if self.steam_reviews() && !matches!((kind, value), (3 | 4, 5)) {
            self.apply_review_filters(cx);
        }
    }
    fn apply_review_filters(&mut self, cx: &mut Context<Self>) {
        let selected = *self.review_state.selected();
        let custom = |index: usize| {
            self.review_state.inputs[index]
                .read(cx)
                .as_str()
                .trim()
                .to_owned()
        };
        let dates = if selected[3] == 5 {
            raesir_backend::details::reviews::date_range(&custom(0), &custom(1))
        } else {
            let days = [0, 1, 7, 30, 365][selected[3]];
            Ok(if days == 0 {
                (0, 0)
            } else {
                let end = raesir_backend::util::unix_now().min(u32::MAX as u64) as u32;
                (end.saturating_sub(days * 86400), end)
            })
        };
        let playtime = if selected[4] == 5 {
            (|| {
                let min = custom(2)
                    .parse::<u32>()
                    .map_err(|_| "Enter a minimum number of whole hours.")?;
                let max = custom(3)
                    .parse::<u32>()
                    .map_err(|_| "Enter a maximum number of whole hours.")?;
                if min > max || max == 0 {
                    return Err(
                        "The maximum playtime must be at least the minimum and greater than zero.",
                    );
                }
                Ok((min, max))
            })()
            .map_err(str::to_owned)
        } else {
            Ok([(0, 0), (0, 1), (1, 10), (10, 100), (100, 0)][selected[4]])
        };
        let ((date_start, date_end), (min, max)) =
            match dates.and_then(|d| playtime.map(|p| (d, p))) {
                Ok(ranges) => ranges,
                Err(error) => {
                    if self.review_state.show_proton {
                        self.review_state.proton.range_error = Some(error);
                    } else {
                        self.review_state.errors[0] = Some(error);
                    }
                    cx.notify();
                    return;
                }
            };
        if self.review_state.show_proton {
            let state = &mut self.review_state.proton;
            state.dates = (date_start, date_end);
            state.playtime = (min, max);
            state.visible = [4; 2];
            state.range_error = None;
            cx.notify();
            return;
        }
        let query = Query {
            review_type: selected[0] as u8,
            purchase_type: [1, 0, 2][selected[1]],
            language: LANGUAGES[selected[2]].1.into(),
            display: selected[5] as u8,
            filter_offtopic: self.review_state.query.filter_offtopic,
            use_review_quality: self.review_state.query.use_review_quality,
            date_start,
            date_end,
            playtime_min: min,
            playtime_max: max,
        };
        self.review_state.query = query;
        self.review_state.generation += 1;
        self.review_state.pages = self
            .data
            .as_ref()
            .and_then(|d| d.steam_reviews.clone())
            .map(|p| SteamReviews {
                appid: p.appid,
                ..Default::default()
            });
        self.review_state.expanded.clear();
        self.reviews_visible = 4;
        self.review_state.recent_visible = 4;
        self.review_state.tasks = [None, None];
        self.review_state.loading = [false; 2];
        self.review_state.errors = [None, None];
        self.request_reviews(false, false, cx);
        if self.review_state.query.display == 0 {
            self.request_reviews(true, false, cx);
        }
        cx.notify();
    }
    fn request_reviews(&mut self, recent: bool, append: bool, cx: &mut Context<Self>) {
        let index = usize::from(recent);
        if self.review_state.loading[index] {
            return;
        }
        let Some(pages) = self
            .review_state
            .pages
            .as_ref()
            .or_else(|| self.data.as_ref()?.steam_reviews.as_ref())
        else {
            return;
        };
        let appid = pages.appid.clone();
        let cursor = if append {
            if recent { &pages.recent } else { &pages.main }
                .cursor
                .clone()
        } else {
            Some("*".into())
        };
        let Some(cursor) = cursor else {
            return;
        };
        if self.review_state.pages.is_none() {
            self.review_state.pages = Some(pages.clone());
        }
        let backend = self.backend.clone();
        let query = self.review_state.query.clone();
        let generation = self.review_state.generation;
        self.review_state.loading[index] = true;
        self.review_state.errors[index] = None;
        self.review_state.tasks[index] = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.review_page(&appid, &query, recent, &cursor) })
                .await;
            this.update(cx, |this, cx| {
                if this.review_state.generation != generation {
                    return;
                }
                this.review_state.loading[index] = false;
                match result {
                    Ok(page) => {
                        if let Some(pages) = &mut this.review_state.pages {
                            let target = if recent {
                                &mut pages.recent
                            } else {
                                &mut pages.main
                            };
                            if append {
                                target.append(page);
                            } else {
                                *target = page;
                            }
                        }
                        if append {
                            if recent {
                                this.review_state.recent_visible += 4;
                            } else {
                                this.reviews_visible += 4;
                            }
                        }
                    }
                    Err(error) => this.review_state.errors[index] = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
    fn review_controls(&self, cx: &mut Context<Self>) -> Div {
        let proton = self.review_state.show_proton;
        let full = proton || self.steam_reviews();
        let toggles = if proton {
            [
                ("Written notes only", self.review_state.proton.notes_only),
                (
                    "Launch options only",
                    self.review_state.proton.launch_options_only,
                ),
            ]
        } else {
            [
                (
                    "Exclude off-topic activity",
                    self.review_state.query.filter_offtopic,
                ),
                (
                    "Prioritize helpful reviews",
                    self.review_state.query.use_review_quality,
                ),
            ]
        };
        let focused_filter = match self.pad_focus {
            Some(super::DetailsPadFocus::ReviewFilter(idx)) => Some(if full {
                idx.min(5)
            } else if idx == 0 {
                0
            } else {
                3
            }),
            _ => None,
        };
        div()
            .flex()
            .flex_wrap()
            .gap(rems(0.65))
            .children(
                (0..6)
                    .filter(|kind| full || matches!(kind, 0 | 3))
                    .map(|kind| {
                        let labels = self.review_options(kind);
                        let selected = self.review_state.selected()[kind].min(labels.len() - 1);
                        let bounds = self.filter_bounds[kind].clone();
                        text_button(("review-filter", kind), labels[selected])
                            .w(rems(12.5))
                            .flex_none()
                            .justify_between()
                            .when(focused_filter == Some(kind), |d| {
                                d.border_1()
                                    .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                    .bg(rgba(crate::console::glyphs::FOCUS_BG))
                            })
                            .child(icon("expand"))
                            .on_prepaint(move |paint, _, _| bounds.set(paint.bounds))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.filter_menu.is_some_and(|(open, _)| open == kind) {
                                    this.close_filter(window, cx);
                                } else {
                                    this.filter_menu = Some((kind, selected));
                                    this.review_state.menu_scroll.scroll_to_item(selected);
                                    window.focus(&this.filter_focus, cx);
                                    cx.notify();
                                }
                            }))
                    }),
            )
            .when(full, |d| {
                d.children(
                    toggles
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, checked))| {
                            text_button(("review-toggle", i), label)
                                .w(rems(17.25))
                                .flex_none()
                                .justify_between()
                                .when(checked, |d| d.child(icon("check")))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.review_state.show_proton {
                                        let state = &mut this.review_state.proton;
                                        if i == 0 {
                                            state.notes_only = !state.notes_only;
                                        } else {
                                            state.launch_options_only = !state.launch_options_only;
                                        }
                                        state.visible = [4; 2];
                                        cx.notify();
                                        return;
                                    }
                                    if i == 0 {
                                        this.review_state.query.filter_offtopic =
                                            !this.review_state.query.filter_offtopic;
                                    } else {
                                        this.review_state.query.use_review_quality =
                                            !this.review_state.query.use_review_quality;
                                    }
                                    this.apply_review_filters(cx);
                                }))
                        }),
                )
            })
    }
    pub(super) fn review_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((kind, highlighted)) = self.filter_menu else {
            return div().into_any_element();
        };
        let selected = self.review_state.selected()[kind];
        let bounds = self.filter_bounds[kind].get();
        let labels = self.review_options(kind);
        let height = labels.len().min(8) as f32 * 2.8 + 1.;
        let above = bounds.bottom() + window.rem_size() * height > window.viewport_size().height;
        let origin = point(
            bounds.left(),
            if above {
                bounds.top() - window.rem_size() * 0.4
            } else {
                bounds.bottom() + window.rem_size() * 0.4
            },
        );
        let menu = pill()
            .id("review-filter-menu")
            .occlude()
            .track_focus(&self.filter_focus)
            .w(rems(16.))
            .p(rems(0.5))
            .rounded(rems(1.))
            .shadow_lg()
            .bg(rgba(0x151515f2))
            .flex_col()
            .items_stretch()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if !this
                    .filter_bounds
                    .iter()
                    .any(|b| b.get().contains(&event.position))
                {
                    this.close_filter(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::ClearSearch, window, cx| {
                this.close_filter(window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let Some((kind, active)) = this.filter_menu else {
                    return;
                };
                let count = this.review_options(kind).len();
                match event.keystroke.key.as_str() {
                    "up" => this.filter_menu = Some((kind, (active + count - 1) % count)),
                    "down" => this.filter_menu = Some((kind, (active + 1) % count)),
                    "home" => this.filter_menu = Some((kind, 0)),
                    "end" => this.filter_menu = Some((kind, count - 1)),
                    "enter" | "space" => this.select_filter(kind, active, window, cx),
                    "escape" | "tab" => this.close_filter(window, cx),
                    _ => return,
                }
                if let Some((_, active)) = this.filter_menu {
                    this.review_state.menu_scroll.scroll_to_item(active);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .id("review-filter-options")
                    .track_scroll(&self.review_state.menu_scroll)
                    .max_h(rems(21.))
                    .overflow_y_scroll()
                    .children(labels.into_iter().enumerate().map(|(index, label)| {
                        text_button(("review-option", index), label)
                            .w_full()
                            .rounded(rems(0.6))
                            .justify_between()
                            .bg(if index == highlighted {
                                rgba(0x303030b3)
                            } else {
                                rgba(0x00000000)
                            })
                            .when(index == selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(
                                div()
                                    .size(rems(1.25))
                                    .when(index == selected, |d| d.child(icon("check"))),
                            )
                            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                if this.filter_menu != Some((kind, index)) {
                                    this.filter_menu = Some((kind, index));
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_filter(kind, index, window, cx)
                            }))
                    })),
            );
        deferred(
            anchored()
                .anchor(if above {
                    Anchor::BottomLeft
                } else {
                    Anchor::TopLeft
                })
                .position(origin)
                .snap_to_window_with_margin(window.rem_size() * 0.5)
                .child(menu),
        )
        .priority(1)
        .into_any_element()
    }
    fn custom_review_range(&self, date: bool, cx: &mut Context<Self>) -> Div {
        let base = if date { 0 } else { 2 };
        let labels = if date {
            ["Start date (YYYY-MM-DD)", "End date (YYYY-MM-DD)"]
        } else {
            ["Minimum hours", "Maximum hours"]
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rems(0.65))
            .child(muted(if date {
                "Date range"
            } else {
                "Playtime at review"
            }))
            .children((0..2).map(|i| {
                pill().w(rems(17.)).px(rems(0.8)).child(
                    text_input(("review-range-input", base + i))
                        .state(self.review_state.inputs[base + i].downgrade())
                        .placeholder(labels[i])
                        .whitespace_nowrap()
                        .overflow_x_scroll()
                        .w_full()
                        .flex_1()
                        .min_w_0()
                        .py(rems(0.6))
                        .caret_color(rgb_to_hsla(rgb(0xf0f8f3)))
                        .selection_color(rgb_to_hsla(rgba(0xffffff40)))
                        .caret_blink_interval_500ms(),
                )
            }))
            .child(
                text_button(
                    if date {
                        "apply-review-dates"
                    } else {
                        "apply-review-hours"
                    },
                    "Apply",
                )
                .on_click(cx.listener(|this, _, _, cx| this.apply_review_filters(cx))),
            )
    }
    pub(super) fn reviews_content(
        &self,
        data: Option<&Details>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let active_tab = self.active_lower_tab(data);
        let proton = active_tab == super::extras::LowerTab::Proton;
        let mut content = div()
            .flex()
            .flex_col()
            .gap(rems(0.9))
            .w_full()
            .min_w_0()
            .when(proton && !self.review_state.proton.loaded, |d| {
                d.min_h(window.viewport_size().height)
            })
            .child(self.review_heading(data, cx));

        match active_tab {
            super::extras::LowerTab::News => {
                if let Some(items) = data.map(|d| d.news.as_slice()).filter(|s| !s.is_empty()) {
                    return content.child(self.news_section(items));
                }
            }
            super::extras::LowerTab::Dlc => {
                if let Some(items) = data.map(|d| d.dlcs.as_slice()).filter(|s| !s.is_empty()) {
                    return content.child(self.dlc_section(items));
                }
            }
            super::extras::LowerTab::Community => {
                if let Some(items) = data
                    .map(|d| d.community.as_slice())
                    .filter(|s| !s.is_empty())
                {
                    return content.child(self.community_section(items));
                }
            }
            super::extras::LowerTab::Reviews | super::extras::LowerTab::Proton => {}
        }

        if active_tab == super::extras::LowerTab::Reviews
            && let Some(friends) = data
                .map(|d| d.friend_reviews.as_slice())
                .filter(|s| !s.is_empty())
        {
            let two_columns = friends.len() > 1
                && window.viewport_size().width >= window.rem_size() * 52.;
            let grid = if two_columns {
                let mut left = Vec::new();
                let mut right = Vec::new();
                for (i, review) in friends.iter().enumerate() {
                    let card = self.review_card(review, format!("friend-{i}"), false, None, cx);
                    if i % 2 == 0 {
                        left.push(card);
                    } else {
                        right.push(card);
                    }
                }
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(rems(0.9))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(rems(0.9))
                            .children(left),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(rems(0.9))
                            .children(right),
                    )
            } else {
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(rems(0.9))
                    .children(friends.iter().enumerate().map(|(i, review)| {
                        self.review_card(review, format!("friend-{i}"), false, None, cx)
                    }))
            };
            content = content.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(rems(0.65))
                    .child(muted("From your friends").font_weight(FontWeight::SEMIBOLD))
                    .child(grid),
            );
        }

        content = content
            .child(self.review_controls(cx))
            .when_some(
                proton
                    .then_some(self.review_state.proton.range_error.as_deref())
                    .flatten(),
                |d, error| d.child(muted(error.to_owned())),
            );

        let steam = self
            .review_state
            .pages
            .as_ref()
            .or_else(|| data?.steam_reviews.as_ref());
        if proton || steam.is_some() {
            let selected = self.review_state.selected();
            if selected[3] == 5 {
                content = content.child(self.custom_review_range(true, cx));
            }
            if selected[4] == 5 {
                content = content.child(self.custom_review_range(false, cx));
            }
            let summary = if proton {
                selected[5] == 0
            } else {
                self.review_state.query.display == 0
            };
            let (main, recent) = if proton {
                self.proton_columns(summary)
            } else {
                let pages = steam.unwrap();
                (
                    self.steam_column(&pages.main, false),
                    self.steam_column(&pages.recent, true),
                )
            };
            content = content.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(rems(1.2))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(self.review_column(main, false, cx)),
                    )
                    .when(summary, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .w(relative(0.34))
                                .flex_none()
                                .min_w_0()
                                .child(self.review_column(recent, true, cx)),
                        )
                    }),
            );
        } else if self.enriching && data.is_some_and(|d| d.reviews.is_empty()) {
            content = content.child(reviews_columns_skeleton());
        } else {
            let since = raesir_backend::details::review_cutoff(
                [0, 1, 7, 30, 365, 0][self.review_state.selected[3]],
            );
            let recommendation = recommendation_filter(self.review_state.selected[0]);
            let matching = data
                .into_iter()
                .flat_map(|data| &data.reviews)
                .filter(|r| r.matches_filters(&since, recommendation))
                .collect::<Vec<_>>();
            if matching.is_empty() {
                let message = if data.is_some_and(|d| d.reviews.is_empty()) {
                    "No written reviews available for this game."
                } else {
                    "No reviews match these filters."
                };
                content = content.child(panel().child(muted(message)));
            }
            content = content
                .children(
                    matching
                        .iter()
                        .take(self.reviews_visible)
                        .enumerate()
                        .map(|(i, r)| self.review_card(r, format!("store-{i}"), false, None, cx)),
                )
                .when(matching.len() > self.reviews_visible, |d| {
                    d.child(
                        text_button("more-reviews", "Show more reviews")
                            .self_start()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reviews_visible += 4;
                                cx.notify();
                            })),
                    )
                });
        }
        content
    }

    fn active_lower_tab(&self, data: Option<&Details>) -> super::extras::LowerTab {
        use super::extras::LowerTab;
        match self.extras.tab {
            LowerTab::Proton if self.review_state.proton_available => LowerTab::Proton,
            LowerTab::News if data.is_some_and(|d| !d.news.is_empty()) => LowerTab::News,
            LowerTab::Dlc if data.is_some_and(|d| !d.dlcs.is_empty()) => LowerTab::Dlc,
            LowerTab::Community if data.is_some_and(|d| !d.community.is_empty()) => {
                LowerTab::Community
            }
            _ if self.review_state.show_proton && self.review_state.proton_available => {
                LowerTab::Proton
            }
            _ => LowerTab::Reviews,
        }
    }

    pub(super) fn available_lower_tabs(&self, data: Option<&Details>) -> Vec<super::extras::LowerTab> {
        use super::extras::LowerTab;
        let mut tabs = vec![LowerTab::Reviews];
        if self.review_state.proton_available {
            tabs.push(LowerTab::Proton);
        }
        if let Some(d) = data {
            if !d.news.is_empty() {
                tabs.push(LowerTab::News);
            }
            if !d.dlcs.is_empty() {
                tabs.push(LowerTab::Dlc);
            }
            if !d.community.is_empty() {
                tabs.push(LowerTab::Community);
            }
        }
        tabs
    }

    pub(super) fn step_lower_tab(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use super::extras::LowerTab;
        let tabs = self.available_lower_tabs(self.data.as_deref());
        if tabs.len() <= 1 {
            return;
        }
        let active = self.active_lower_tab(self.data.as_deref());
        let idx = tabs.iter().position(|&t| t == active).unwrap_or(0) as isize;
        let tab = tabs[(idx + delta).rem_euclid(tabs.len() as isize) as usize];
        self.extras.tab = tab;
        self.review_state.show_proton = tab == LowerTab::Proton;
        if self.filter_menu.is_some() {
            self.close_filter(window, cx);
        }
        if tab == LowerTab::Proton && !self.review_state.proton.loaded {
            self.request_proton_reviews(false, false, cx);
        }
        self.pad_focus = Some(super::DetailsPadFocus::ReviewFilter(0));
        self.scroll_to_reviews(window, cx);
        cx.notify();
    }

    fn review_heading(&self, data: Option<&Details>, cx: &mut Context<Self>) -> Div {
        use super::extras::LowerTab;
        let mut tabs: Vec<(LowerTab, String)> = vec![(LowerTab::Reviews, "Player Reviews".into())];
        if self.review_state.proton_available {
            tabs.push((LowerTab::Proton, "ProtonDB reviews".into()));
        }
        if let Some(d) = data {
            if !d.news.is_empty() {
                tabs.push((LowerTab::News, format!("News ({})", d.news.len())));
            }
            if !d.dlcs.is_empty() {
                let owned = d.dlcs.iter().filter(|item| item.owned).count();
                let label = if owned > 0 {
                    format!("DLC ({owned}/{})", d.dlcs.len())
                } else {
                    format!("DLC ({})", d.dlcs.len())
                };
                tabs.push((LowerTab::Dlc, label));
            }
            if !d.community.is_empty() {
                tabs.push((LowerTab::Community, "Community".into()));
            }
        }
        if tabs.len() == 1 {
            return heading("Player Reviews");
        }
        let pad_family = self
            .owner
            .upgrade()
            .filter(|o| o.read(cx).console_mode)
            .map(|o| o.read(cx).gamepad_family);
        let active = self.active_lower_tab(data);
        pill()
            .self_start()
            .px(rems(0.55))
            .py(rems(0.3))
            .gap(rems(0.4))
            .when_some(pad_family, |d, fam| {
                d.child(crate::console::glyphs::glyph_badge(
                    fam,
                    crate::gamepad::Pad::LB,
                ))
            })
            .children(tabs.into_iter().enumerate().map(|(idx, (tab, label))| {
                let selected = tab == active;
                text_button(("details-lower-tab", idx), label)
                    .rounded_full()
                    .font_weight(FontWeight::SEMIBOLD)
                    .role(Role::Button)
                    .tab_index(0)
                    .focus_visible(|button| button.bg(rgba(0xffffff30)))
                    .aria_toggled(Toggled::from(selected))
                    .when(selected, |button| button.bg(rgba(0xffffff26)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.extras.tab != tab {
                            this.extras.tab = tab;
                            this.review_state.show_proton = tab == LowerTab::Proton;
                            if this.filter_menu.is_some() {
                                this.close_filter(window, cx);
                            }
                            if tab == LowerTab::Proton && !this.review_state.proton.loaded {
                                this.request_proton_reviews(false, false, cx);
                            }
                            cx.notify();
                        }
                    }))
            }))
            .when_some(pad_family, |d, fam| {
                d.child(crate::console::glyphs::glyph_badge(
                    fam,
                    crate::gamepad::Pad::RB,
                ))
            })
    }

    fn steam_column<'a>(&'a self, page: &'a Page, recent: bool) -> ReviewColumn<'a> {
        let index = usize::from(recent);
        ReviewColumn {
            reviews: page.reviews.iter().collect(),
            summary: if !recent {
                compact_steam_summary(&page.summary)
            } else {
                Default::default()
            },
            loading: self.review_state.loading[index],
            error: self.review_state.errors[index]
                .as_deref()
                .or(page.error.as_deref()),
            more: page.cursor.is_some(),
        }
    }

    fn proton_columns(&self, summary: bool) -> (ReviewColumn<'_>, ReviewColumn<'_>) {
        use raesir_backend::details::display_date;

        let state = &self.review_state.proton;
        let (date_start, date_end) = state.dates;
        let (min_hours, max_hours) = state.playtime;
        let since = display_date(&date_start.to_string());
        let until = display_date(&date_end.to_string());
        let recommendation = recommendation_filter(state.selected[0]);
        let device = [
            None,
            Some(proton::Device::Pc),
            Some(proton::Device::SteamDeck),
            Some(proton::Device::Chromebook),
        ][state.selected[1]];
        let version = [
            None,
            Some(proton::Proton::Official),
            Some(proton::Proton::Ge),
            Some(proton::Proton::Experimental),
            Some(proton::Proton::Native),
        ][state.selected[2]];
        let mut matching: Vec<_> = state
            .page
            .reports
            .iter()
            .filter(|report| {
                let review = &report.review;
                recommendation.is_none_or(|value| review.recommended() == Some(value))
                    && (date_end == 0
                        || (!review.date.is_empty()
                            && review.date >= since
                            && review.date <= until))
                    && ((min_hours == 0 && max_hours == 0)
                        || review.hours_at_review.is_some_and(|hours| {
                            hours >= f64::from(min_hours)
                                && (max_hours == 0 || hours <= f64::from(max_hours))
                        }))
                    && device.is_none_or(|value| report.device == value)
                    && version.is_none_or(|value| report.proton == value)
                    && (!state.notes_only || report.has_notes)
                    && (!state.launch_options_only || report.has_launch_options)
            })
            .collect();
        matching.sort_by(|left, right| right.review.date.cmp(&left.review.date));
        let recent = matching.iter().map(|report| &report.review).collect();
        if summary {
            matching.sort_by_key(|report| !report.has_notes);
        }
        let column = |reviews, summary| ReviewColumn {
            reviews,
            summary,
            loading: state.task.is_some(),
            error: state.error.as_deref(),
            more: state.page.next.is_some(),
        };
        (
            column(
                matching.into_iter().map(|report| &report.review).collect(),
                if state.loaded {
                    format!("{} reviews", compact_count(state.page.total))
                } else {
                    Default::default()
                },
            ),
            column(recent, String::new()),
        )
    }

    fn review_column(&self, column: ReviewColumn<'_>, recent: bool, cx: &mut Context<Self>) -> Div {
        let index = usize::from(recent);
        let proton = self.review_state.show_proton;
        let visible = if proton {
            self.review_state.proton.visible[index]
        } else if recent {
            self.review_state.recent_visible
        } else {
            self.reviews_visible
        };
        let count = column.reviews.len();
        let source = if proton { "proton" } else { "steam" };
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(rems(0.9))
            .when(recent, |d| d.child(heading("Recently posted")))
            .when(!column.summary.is_empty(), |d| {
                d.child(muted(column.summary).text_color(rgb(0xffffff)))
            })
            .when(column.loading && count == 0, |d| {
                d.child(review_cards_skeleton(if recent { 2 } else { 3 }, recent))
            })
            .when(column.loading && count > 0, |d| {
                d.child(
                    pill()
                        .self_start()
                        .p(rems(0.8))
                        .gap(rems(0.6))
                        .child(spinner(
                            if recent {
                                "recent-reviews-loading"
                            } else {
                                "main-reviews-loading"
                            },
                            1.2,
                        ))
                        .child("Loading reviews…"),
                )
            })
            .when_some(column.error.filter(|_| !proton || !recent), |d, error| {
                d.child(
                    panel().child(muted(error.to_owned())).child(
                        text_button(("retry-reviews", index), "Retry")
                            .self_start()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if proton {
                                    this.request_proton_reviews(
                                        recent,
                                        this.review_state.proton.loaded,
                                        cx,
                                    );
                                } else {
                                    this.request_reviews(recent, !page_is_empty(this, recent), cx);
                                }
                            })),
                    ),
                )
            })
            .when(
                count == 0 && !column.loading && column.error.is_none(),
                |d| {
                    let message = match (proton, column.more) {
                        (true, true) => "No matching reviews on the loaded pages.",
                        (true, false) => "No reviews match these filters.",
                        (false, _) => "No written reviews match these filters.",
                    };
                    d.child(panel().child(muted(message)))
                },
            )
            .children(
                column
                    .reviews
                    .into_iter()
                    .take(visible)
                    .enumerate()
                    .map(|(i, r)| {
                        self.review_card(
                            r,
                            format!("{source}-{index}-{i}-{}", r.id),
                            recent,
                            None,
                            cx,
                        )
                    }),
            )
            .when(!column.loading && (count > visible || column.more), |d| {
                d.child(
                    text_button(
                        (
                            if proton {
                                "more-proton-reviews"
                            } else {
                                "more-steam-reviews"
                            },
                            index,
                        ),
                        "Show more reviews",
                    )
                    .self_start()
                    .child(icon("more"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let visible = if proton {
                            &mut this.review_state.proton.visible[index]
                        } else if recent {
                            &mut this.review_state.recent_visible
                        } else {
                            &mut this.reviews_visible
                        };
                        if *visible < count {
                            *visible += 4;
                            cx.notify();
                        } else if proton {
                            this.request_proton_reviews(recent, true, cx);
                        } else {
                            this.request_reviews(recent, true, cx);
                        }
                    })),
                )
            })
    }
    pub(super) fn review_card(
        &self,
        review: &Review,
        key: String,
        compact: bool,
        comment_links: Option<&[raesir_backend::details::comments::CommentLink]>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let expanded = self.review_state.expanded.contains(&key);
        let mut footer = vec![];
        if !review.date.is_empty() {
            footer.push(format!("Posted {}", review.date));
        }
        if let Some(hours) = review.hours.filter(|hours| *hours >= 0.05) {
            footer.push(format!("{hours:.1} hours played"));
        }
        if let Some(hours) = review.hours_at_review.filter(|hours| *hours >= 0.05) {
            footer.push(format!("{hours:.1} hours at review"));
        }
        if !review.platform.is_empty() {
            footer.push(review.platform.clone());
        }
        let mut reactions = Vec::new();
        if let Some(helpful) = review.helpful.filter(|count| *count > 0) {
            reactions.push(format!("{helpful} found this helpful"));
        }
        if let Some(funny) = review.funny.filter(|count| *count > 0) {
            reactions.push(format!("{funny} funny"));
        }
        let author = review.display_author().to_owned();
        let url = (!review.steam_id.is_empty())
            .then(|| format!("https://steamcommunity.com/profiles/{}/", review.steam_id));
        let title_len = if review.title.is_empty() {
            0
        } else {
            review.title.len() + 1
        };
        let mut preview = if title_len == 0 {
            review.text.clone()
        } else {
            format!("{}\n{}", review.title, review.text)
        };
        let limit = if compact { 220 } else { 650 };
        let cutoff = preview
            .grapheme_indices(true)
            .nth(limit)
            .map(|(index, _)| index);
        let long = cutoff.is_some();
        let visible_len = if let Some(cutoff) = cutoff.filter(|_| !expanded) {
            let len = preview[..cutoff].trim_end().len();
            preview.truncate(len);
            preview.push('…');
            len
        } else {
            preview.len()
        };
        let body = if let Some(formatted) = comment_links {
            let links = raesir_backend::details::comments::links(&review.text, formatted);
            let visible_links = links
                .into_iter()
                .take_while(|link| title_len + link.range.end <= visible_len)
                .map(|mut link| {
                    link.range = title_len + link.range.start..title_len + link.range.end;
                    link
                });
            super::mod_view::comment_paragraph(&preview, visible_links)
        } else {
            review_paragraph(preview)
        };
        let body = body.w_full().min_w_0().max_w_full().flex_none();
        panel()
            .id(SharedString::from(format!("review-card-{key}")))
            .w_full()
            .min_w_0()
            .max_w_full()
            .flex_none()
            .overflow_hidden()
            .p(rems(1.1))
            .gap(rems(0.65))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(rems(0.65))
                    .when_some(review.recommended(), |d, good| {
                        d.child(
                            icon(if good { "thumb-up" } else { "thumb-down" })
                                .flex_none()
                                .text_color(rgb(if good { 0x65d69a } else { 0xf4787b })),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("author-{key}")))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if author.is_empty() {
                                "Player".into()
                            } else {
                                author
                            })
                            .when_some(url, |d, url| {
                                d.cursor_pointer().on_click(move |_, _, cx| {
                                    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                                        cx.open_url(&url);
                                    }
                                })
                            }),
                    ),
            )
            .when(
                !review.rating.is_empty()
                    && !matches!(
                        review.rating.to_ascii_lowercase().as_str(),
                        "recommended" | "not recommended"
                    ),
                |d| d.child(review_note(review.rating.clone())),
            )
            .when(!review.title.is_empty() || !review.text.is_empty(), |d| {
                d.child(body)
            })
            .when(long, |d| {
                d.child(
                    text_button(
                        SharedString::from(format!("expand-{key}")),
                        if expanded { "Read less" } else { "Read more" },
                    )
                    .self_start()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.review_state.expanded.remove(&key) {
                            this.review_state.expanded.insert(key.clone());
                        }
                        cx.notify();
                    })),
                )
            })
            .when(!footer.is_empty(), |d| {
                d.child(review_note(footer.join(" · ")))
            })
            .when(!reactions.is_empty(), |d| {
                d.child(review_note(reactions.join(" · ")))
            })
            .when(review.received_free, |d| {
                d.child(review_note("Product received for free"))
            })
    }
}
// Every review child gets the card's available width before text measurement.
// This keeps metadata wrapping with the body instead of sizing to its contents.
fn review_note(text: impl Into<SharedString>) -> Div {
    muted(text).w_full().min_w_0().max_w_full().flex_none()
}

fn recommendation_filter(selected: usize) -> Option<bool> {
    match selected {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

pub(super) fn reviews_skeleton() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(0.9))
        .w_full()
        .min_w_0()
        .child(heading("Player Reviews"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(rems(0.5))
                .children([7.5, 6.5, 6.0, 7.0].map(|w| skeleton_block(w, 2.3).rounded_full())),
        )
        .child(reviews_columns_skeleton())
}

fn reviews_columns_skeleton() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_start()
        .gap(rems(1.2))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(review_cards_skeleton(3, false)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .w(relative(0.34))
                .flex_none()
                .min_w_0()
                .child(review_cards_skeleton(2, true)),
        )
}

fn review_cards_skeleton(count: usize, compact: bool) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(rems(0.9))
        .children((0..count).map(|_| {
            let lines: &[f32] = if compact {
                &[0.95, 0.72]
            } else {
                &[1.0, 0.94, 0.68]
            };
            panel()
                .w_full()
                .min_w_0()
                .p(rems(1.1))
                .gap(rems(0.65))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.65))
                        .child(skeleton_block(1.3, 1.3).rounded_full())
                        .child(skeleton_block(8.5, 1.05)),
                )
                .child(skeleton_lines(lines))
                .child(skeleton_block(11., 0.85))
        }))
}

pub(super) fn compact_count(count: u64) -> String {
    let (scale, suffix) = match count {
        0..1000 => return count.to_string(),
        1000..999_950 => (1000., "k"),
        _ => (1_000_000., "M"),
    };
    let value = format!("{:.1}", count as f64 / scale);
    format!("{}{suffix}", value.strip_suffix(".0").unwrap_or(&value))
}

fn compact_steam_summary(summary: &str) -> String {
    let Some(prefix) = summary.strip_suffix(" reviews") else {
        return summary.to_owned();
    };
    let (label, count) = prefix.rsplit_once(" · ").unwrap_or(("", prefix));
    let Ok(count) = count.parse::<u64>() else {
        return summary.to_owned();
    };
    let count = compact_count(count);
    if label.is_empty() {
        format!("{count} reviews")
    } else {
        format!("{label} · {count} reviews")
    }
}

fn page_is_empty(this: &DetailsPage, recent: bool) -> bool {
    this.review_state
        .pages
        .as_ref()
        .or_else(|| this.data.as_ref()?.steam_reviews.as_ref())
        .is_none_or(|p| {
            if recent {
                p.recent.reviews.is_empty()
            } else {
                p.main.reviews.is_empty()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::compact_steam_summary;

    #[test]
    fn cached_steam_review_summaries_display_compact_counts() {
        assert_eq!(
            compact_steam_summary("Overwhelmingly Positive · 1340075 reviews"),
            "Overwhelmingly Positive · 1.3M reviews"
        );
        assert_eq!(
            compact_steam_summary("Very Positive · 34075 reviews"),
            "Very Positive · 34.1k reviews"
        );
        assert_eq!(compact_steam_summary("999999 reviews"), "1M reviews");
        assert_eq!(
            compact_steam_summary("Mixed · 20 reviews"),
            "Mixed · 20 reviews"
        );
    }
}
