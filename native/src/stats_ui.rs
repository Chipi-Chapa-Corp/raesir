mod steam_replay;
mod visuals;

use crate::{
    Launcher, artwork, header,
    icons::icon,
    stats_card_export::{
        CardDonutSlice, CardTheme, ShareCardInput, extract_rgba, save_styled_share_card,
    },
    theme,
    views::text_button_base,
};
use gpui::{prelude::*, *};
use raesir_backend::{
    game_sessions::{
        GoalProgress, NaiveDate, PeriodStats, StatsPeriod, YearInReview, date_year, format_duration,
        format_hours, today_utc,
    },
    steam::replay::available_years as steam_replay_years,
};
use std::{collections::HashMap, sync::Arc};
use steam_replay::{SteamReplayState, chapter_scrubber};
use visuals::{
    DonutSegment, SkylineBar, animated_count_div, animated_donut_ring, animated_entrance,
    animated_meter_bar, animated_progress_line, animated_skyline, animated_stat_figure,
    fullscreen_backdrop, poster_art, static_stat_figure, stats_tooltip_builder,
};

pub(crate) const REVIEW_SLIDES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatsView {
    Dashboard,
    YearInReview { year: i32, slide: usize },
    SteamReplay { year: i32, slide: usize },
}

pub(crate) struct StatsModalState {
    pub view: StatsView,
    pub period: StatsPeriod,
    pub anchor: NaiveDate,
    pub stats: PeriodStats,
    pub review: Option<YearInReview>,
    pub steam_replay: SteamReplayState,
    pub steam_replay_request_id: u64,
    pub steam_covers: HashMap<u32, Arc<RenderImage>>,
    pub available_years: Vec<i32>,
    pub scroll: ScrollHandle,
    pub focus: FocusHandle,
    pub hovered_bar: Option<usize>,
    pub hovered_donut: Option<usize>,
    pub goal_picker_open: bool,
    pub exporting: bool,
    pub blur_cache: HashMap<String, Arc<RenderImage>>,
    pub recap_keys: Vec<String>,
}

impl StatsModalState {
    pub(crate) fn step_review_slide(&mut self, delta: isize) -> bool {
        let slide = match &mut self.view {
            StatsView::YearInReview { slide, .. } => slide,
            StatsView::SteamReplay { slide, .. }
                if matches!(self.steam_replay, SteamReplayState::Ready(_)) =>
            {
                slide
            }
            _ => return false,
        };
        let next = (*slide as isize + delta).clamp(0, (REVIEW_SLIDES - 1) as isize) as usize;
        if next != *slide {
            *slide = next;
            self.hovered_bar = None;
            self.hovered_donut = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn jump_review_slide(&mut self, index: usize) -> bool {
        let slide = match &mut self.view {
            StatsView::YearInReview { slide, .. } => slide,
            StatsView::SteamReplay { slide, .. }
                if matches!(self.steam_replay, SteamReplayState::Ready(_)) =>
            {
                slide
            }
            _ => return false,
        };
        let next = index.min(REVIEW_SLIDES - 1);
        if next != *slide {
            *slide = next;
            self.hovered_bar = None;
            self.hovered_donut = None;
            true
        } else {
            false
        }
    }
}

impl Launcher {
    fn game_title_map(&self) -> HashMap<String, String> {
        self.games
            .iter()
            .map(|g| (g.source.key.clone(), g.title.clone()))
            .collect()
    }

    pub(crate) fn open_statistics(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        let today = today_utc();
        let titles = self.game_title_map();
        let mut period = StatsPeriod::Month;
        let mut stats = self.backend.period_stats(period, today, &titles);
        let month_has_daily_bars = stats.buckets.iter().any(|b| b.seconds > 0);
        if !month_has_daily_bars {
            let year_stats = self.backend.period_stats(StatsPeriod::Year, today, &titles);
            if year_stats.total_seconds > 0 {
                period = StatsPeriod::Year;
                stats = year_stats;
            } else if stats.total_seconds == 0 {
                let all_stats = self.backend.period_stats(StatsPeriod::AllTime, today, &titles);
                if all_stats.total_seconds > 0 {
                    period = StatsPeriod::AllTime;
                    stats = all_stats;
                }
            }
        }
        let current_year = date_year(today);
        let mut recap_keys = Vec::new();
        if let Some(sr) = self.backend.any_cached_steam_replay(current_year) {
            for g in sr.top_games.iter().take(3) {
                recap_keys.push(format!("steam:{}", g.appid));
            }
        }
        let current_review = self.backend.year_in_review(current_year, &titles);
        for g in current_review.top_games.iter().take(3) {
            recap_keys.push(g.game_key.clone());
        }
        let available_years = self.backend.available_stat_years();
        self.stats_modal = Some(StatsModalState {
            view: StatsView::Dashboard,
            period,
            anchor: today,
            stats,
            review: None,
            steam_replay: SteamReplayState::Idle,
            steam_replay_request_id: 0,
            steam_covers: HashMap::new(),
            available_years,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            hovered_bar: None,
            hovered_donut: None,
            goal_picker_open: false,
            exporting: false,
            blur_cache: HashMap::new(),
            recap_keys,
        });
        for index in self.stats_artwork_indices() {
            artwork::request_library(self, index, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_statistics(&mut self, cx: &mut Context<Self>) {
        self.stats_modal = None;
        cx.notify();
    }

    pub(crate) fn dismiss_statistics(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(state) = self.stats_modal.as_mut() else {
            return false;
        };
        if matches!(
            state.view,
            StatsView::YearInReview { .. } | StatsView::SteamReplay { .. }
        ) {
            state.view = StatsView::Dashboard;
            cx.notify();
            return true;
        }
        self.stats_modal = None;
        cx.notify();
        true
    }

    pub(crate) fn refresh_statistics_if_open(&mut self, cx: &mut Context<Self>) {
        if self.stats_modal.is_none() {
            return;
        }
        let titles = self.game_title_map();
        let available_years = self.backend.available_stat_years();
        let current_year = date_year(today_utc());
        let mut recap_keys = Vec::new();
        if let Some(sr) = self.backend.any_cached_steam_replay(current_year) {
            for g in sr.top_games.iter().take(3) {
                recap_keys.push(format!("steam:{}", g.appid));
            }
        }
        let current_review = self.backend.year_in_review(current_year, &titles);
        for g in current_review.top_games.iter().take(3) {
            recap_keys.push(g.game_key.clone());
        }
        let Some(state) = self.stats_modal.as_mut() else {
            return;
        };
        state.available_years = available_years;
        state.recap_keys = recap_keys;
        state.stats = self.backend.period_stats(state.period, state.anchor, &titles);
        if let StatsView::YearInReview { year, .. } = state.view {
            state.review = Some(self.backend.year_in_review(year, &titles));
        }
        cx.notify();
    }

    pub(crate) fn cycle_statistics_period(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(cur) = self.stats_modal.as_ref().map(|s| s.period) else {
            return;
        };
        let all = StatsPeriod::ALL;
        let idx = all.iter().position(|&p| p == cur).unwrap_or(0) as isize;
        let next = all[(idx + delta).rem_euclid(all.len() as isize) as usize];
        self.set_statistics_period(next, cx);
    }

    pub(crate) fn scroll_statistics(&mut self, delta_y: f32, cx: &mut Context<Self>) {
        let Some(state) = self.stats_modal.as_ref() else {
            return;
        };
        let cur = state.scroll.offset();
        let next_y = (f32::from(cur.y) - delta_y).min(0.);
        state.scroll.set_offset(point(cur.x, px(next_y)));
        cx.notify();
    }

    fn set_statistics_period(&mut self, period: StatsPeriod, cx: &mut Context<Self>) {
        let titles = self.game_title_map();
        let Some(state) = self.stats_modal.as_mut() else {
            return;
        };
        state.period = period;
        state.anchor = today_utc();
        state.hovered_bar = None;
        state.hovered_donut = None;
        state.stats = self.backend.period_stats(period, state.anchor, &titles);
        cx.notify();
    }

    pub(crate) fn step_statistics_period(&mut self, delta: i32, cx: &mut Context<Self>) {
        let titles = self.game_title_map();
        let today = today_utc();
        let Some(state) = self.stats_modal.as_mut() else {
            return;
        };
        if delta > 0 && !state.period.can_step_forward(state.anchor, today) {
            return;
        }
        state.anchor = state.period.step(state.anchor, delta);
        state.hovered_bar = None;
        state.hovered_donut = None;
        state.stats = self.backend.period_stats(state.period, state.anchor, &titles);
        cx.notify();
    }

    fn open_year_in_review(&mut self, year: i32, cx: &mut Context<Self>) {
        let titles = self.game_title_map();
        let review = self.backend.year_in_review(year, &titles);
        let top_keys: Vec<String> = review
            .top_games
            .iter()
            .take(5)
            .map(|g| g.game_key.clone())
            .collect();
        for key in top_keys {
            if let Some(index) = self.games.iter().position(|g| g.source.key == key) {
                artwork::request(self, index, cx);
            }
        }
        if let Some(state) = self.stats_modal.as_mut() {
            state.review = Some(review);
            state.view = StatsView::YearInReview { year, slide: 0 };
            state.hovered_bar = None;
            state.hovered_donut = None;
        }
        cx.notify();
    }

    fn update_yearly_goal_target(&mut self, year: i32, target: Option<u32>, cx: &mut Context<Self>) {
        self.backend.set_yearly_goal_target(year, target);
        self.refresh_statistics_if_open(cx);
    }

    fn toggle_statistics_beaten(&mut self, year: i32, game_key: String, cx: &mut Context<Self>) {
        self.backend.toggle_beaten_game(year, &game_key);
        self.refresh_statistics_if_open(cx);
    }

    fn export_year_in_review_png(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self
            .stats_modal
            .as_ref()
            .filter(|s| !s.exporting)
            .and_then(|s| s.review.clone())
        else {
            return;
        };
        let covers: Vec<image_codec::RgbaImage> = review
            .top_games
            .iter()
            .take(3)
            .filter_map(|g| self.game_cover_image(&g.game_key))
            .filter_map(|img| extract_rgba(&img))
            .collect();
        let donut_slices: Vec<CardDonutSlice> = review
            .store_breakdown
            .iter()
            .take(4)
            .map(|s| CardDonutSlice {
                label: s.name.clone(),
                share_pct: s.share_pct,
            })
            .collect();
        let directory = dirs::picture_dir()
            .or_else(dirs::download_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| self.backend.data.clone());
        let filename = format!("raesir-year-in-review-{}.png", review.year);
        if let Some(state) = self.stats_modal.as_mut() {
            state.exporting = true;
        }
        cx.notify();

        let prompt = cx.prompt_for_new_path(&directory, Some(&filename));
        cx.spawn(async move |this, cx| {
            let chosen = prompt.await;
            let path = match chosen {
                Ok(Ok(Some(path))) => Some(path),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(state) = this.stats_modal.as_mut() {
                            state.exporting = false;
                        }
                        this.notice(error.to_string(), cx);
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(state) = this.stats_modal.as_mut() {
                            state.exporting = false;
                        }
                        this.notice(error.to_string(), cx);
                    });
                    return;
                }
            };
            let Some(mut path) = path else {
                let _ = this.update(cx, |this, cx| {
                    if let Some(state) = this.stats_modal.as_mut() {
                        state.exporting = false;
                    }
                    cx.notify();
                });
                return;
            };
            if path.extension().is_none() {
                path.set_extension("png");
            }
            let save_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    save_styled_share_card(
                        &save_path,
                        &ShareCardInput {
                            review: &review,
                            theme: CardTheme::Raesir,
                            covers: &covers,
                            donut_slices: &donut_slices,
                        },
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = this.stats_modal.as_mut() {
                    state.exporting = false;
                }
                match result {
                    Ok(()) => {
                        this.notice(format!("Saved share card to {}", path.display()), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn game_cover_image(&self, game_key: &str) -> Option<Arc<RenderImage>> {
        let game = self.games.iter().find(|g| g.source.key == game_key)?;
        game.poster.clone().or_else(|| game.card_poster.clone())
    }

    pub(crate) fn stats_artwork_indices(&self) -> Vec<usize> {
        let Some(state) = &self.stats_modal else {
            return Vec::new();
        };
        let mut keys: Vec<String> = Vec::new();
        for g in state.stats.top_games.iter().take(12) {
            keys.push(g.game_key.clone());
        }
        keys.extend(state.recap_keys.iter().cloned());
        if let Some(review) = &state.review {
            for g in review.top_games.iter().take(12) {
                keys.push(g.game_key.clone());
            }
            if let Some(top) = &review.top_game {
                keys.push(top.game_key.clone());
            }
        }
        if let SteamReplayState::Ready(replay) = &state.steam_replay {
            for g in replay.top_games.iter().take(12) {
                keys.push(format!("steam:{}", g.appid));
            }
        }
        let mut out = Vec::new();
        for key in keys {
            if let Some(idx) = self.games.iter().position(|g| g.source.key == key)
                && !out.contains(&idx)
            {
                out.push(idx);
            }
        }
        out
    }

    fn blurred_cover_for_game(&mut self, game_key: &str) -> Option<Arc<RenderImage>> {
        if let Some(cached) = self
            .stats_modal
            .as_ref()
            .and_then(|s| s.blur_cache.get(game_key).cloned())
        {
            return Some(cached);
        }
        let image = self.game_cover_image(game_key)?;
        let blurred = artwork::blurred_render(&image)?;
        if let Some(state) = self.stats_modal.as_mut() {
            state.blur_cache.insert(game_key.to_owned(), blurred.clone());
        }
        Some(blurred)
    }

    pub(super) fn minimal_replay_top_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let back = header::pill()
            .id("replay-back")
            .px(rems(1.05))
            .h(rems(3.0))
            .gap(rems(0.5))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
            .child(icon("back").size(rems(1.15)))
            .child(
                div()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Back"),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(state) = this.stats_modal.as_mut() {
                    state.view = StatsView::Dashboard;
                    state.hovered_bar = None;
                    state.hovered_donut = None;
                }
                cx.notify();
            }));

        div()
            .absolute()
            .top(rems(0.7))
            .left(rems(1.1))
            .right(rems(1.1))
            .flex()
            .items_center()
            .justify_between()
            .child(back)
            .when(crate::client_titlebar(window) && !self.console_mode, |d| {
                d.child(header::window_controls(
                    cx.weak_entity(),
                    header::BUTTON_WIDTH,
                ))
            })
    }

    fn overview_top_bar(
        &self,
        right_controls: Div,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let back = header::pill()
            .id("stats-back-library")
            .px(rems(0.65))
            .h(rems(3.0))
            .gap(rems(0.45))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
            .child(icon("back").size(rems(1.15)))
            .when(self.console_mode, |d| {
                d.child(crate::console::glyphs::glyph_badge(
                    self.gamepad_family,
                    crate::gamepad::Pad::B,
                ))
            })
            .when(!self.console_mode, |d| {
                d.child(
                    div()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Library"),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_statistics(cx);
            }));

        div()
            .absolute()
            .top(rems(0.7))
            .left(rems(1.1))
            .right(rems(1.1))
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(0.75))
            .child(back)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .child(right_controls)
                    .when(crate::client_titlebar(window) && !self.console_mode, |d| {
                        d.child(header::window_controls(
                            cx.weak_entity(),
                            header::BUTTON_WIDTH,
                        ))
                    }),
            )
    }

    pub(crate) fn statistics_modal(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = self.stats_modal.as_ref().map(|s| s.view) else {
            return div().into_any_element();
        };
        match view {
            StatsView::Dashboard => self.statistics_dashboard_fullscreen(window, cx),
            StatsView::YearInReview { year, slide } => {
                self.year_in_review_fullscreen(year, slide, window, cx)
            }
            StatsView::SteamReplay { year, slide } => {
                self.steam_replay_fullscreen(year, slide, window, cx)
            }
        }
    }

    fn statistics_dashboard_fullscreen(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.stats_modal.as_ref() else {
            return div().into_any_element();
        };
        let period = state.period;
        let anchor = state.anchor;
        let today = today_utc();
        let can_step_forward = period.can_step_forward(anchor, today);
        let stats = state.stats.clone();
        let scroll = state.scroll.clone();
        let focus = state.focus.clone();
        let hovered_bar = state.hovered_bar;
        let goal_picker_open = state.goal_picker_open;
        let review_year = stats.year;
        let available_years = state.available_years.clone();
        let top_game_key = stats.top_games.first().map(|g| g.game_key.clone());

        let blurred_backdrop = top_game_key
            .as_deref()
            .and_then(|key| self.blurred_cover_for_game(key));

        let cover_map: HashMap<String, Arc<RenderImage>> = stats
            .top_games
            .iter()
            .take(6)
            .filter_map(|g| {
                self.game_cover_image(&g.game_key)
                    .map(|img| (g.game_key.clone(), img))
            })
            .collect();

        let year_candidates: Vec<(String, String, bool)> = if goal_picker_open {
            let year_stats =
                self.backend
                    .period_stats(StatsPeriod::Year, anchor, &self.game_title_map());
            let mut list: Vec<(String, String, bool)> = year_stats
                .top_games
                .into_iter()
                .map(|g| (g.game_key, g.title, g.beaten))
                .collect();
            if list.is_empty() {
                for game in self.games.iter().take(16) {
                    let beaten = self.backend.is_beaten(review_year, &game.source.key);
                    list.push((game.source.key.clone(), game.title.clone(), beaten));
                }
            }
            list
        } else {
            Vec::new()
        };

        let max_bucket = stats.buckets.iter().map(|b| b.seconds).max().unwrap_or(0);
        let skyline_bars: Vec<SkylineBar> = stats
            .buckets
            .iter()
            .enumerate()
            .map(|(idx, b)| {
                let is_peak = max_bucket > 0 && b.seconds == max_bucket;
                let dense = stats.buckets.len() > 14;
                let show_label = !dense
                    || idx == 0
                    || idx + 1 == stats.buckets.len()
                    || (idx + 1) % 5 == 0;
                let dur = format_duration(b.seconds);
                let mut details = Vec::new();
                if b.sessions > 0 {
                    details.push(format!(
                        "{} {}",
                        b.sessions,
                        if b.sessions == 1 { "session" } else { "sessions" }
                    ));
                }
                SkylineBar {
                    label: if show_label {
                        b.label.clone()
                    } else {
                        String::new()
                    },
                    value: b.seconds,
                    highlight: is_peak,
                    peak_note: None,
                    value_note: (b.seconds > 0).then(|| dur.clone()),
                    tooltip_title: b.detail_label.clone(),
                    tooltip_value: if b.seconds > 0 {
                        dur
                    } else {
                        "No playtime".into()
                    },
                    tooltip_details: details,
                }
            })
            .collect();

        let max_game_secs = stats
            .top_games
            .first()
            .map_or(1, |g| g.total_seconds.max(1));

        let period_controls = div()
            .flex()
            .items_center()
            .gap(rems(0.5))
            .child(
                header::pill()
                    .px(rems(0.55))
                    .gap(rems(0.35))
                    .when(self.console_mode, |d| {
                        d.child(crate::console::glyphs::glyph_badge(
                            self.gamepad_family,
                            crate::gamepad::Pad::LB,
                        ))
                    })
                    .children(StatsPeriod::ALL.into_iter().enumerate().map(
                        |(idx, choice)| {
                            let active = choice == period;
                            div()
                                .id(("stats-period", idx))
                                .px(rems(0.85))
                                .py(rems(0.35))
                                .rounded_full()
                                .cursor_pointer()
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .bg(if active {
                                    rgba(0xffffff24)
                                } else {
                                    rgba(0x00000000)
                                })
                                .text_color(if active {
                                    rgb(theme::TEXT_HI)
                                } else {
                                    rgb(theme::TEXT_MID)
                                })
                                .hover(|s| s.bg(rgba(0xffffff1a)).text_color(rgb(theme::TEXT_HI)))
                                .child(choice.label())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_statistics_period(choice, cx);
                                }))
                        },
                    ))
                    .when(self.console_mode, |d| {
                        d.child(crate::console::glyphs::glyph_badge(
                            self.gamepad_family,
                            crate::gamepad::Pad::RB,
                        ))
                    }),
            )
            .when(period != StatsPeriod::AllTime, |d| {
                d.child(
                    header::pill()
                        .px(rems(0.55))
                        .gap(rems(0.35))
                        .when(self.console_mode, |d| {
                            d.child(crate::console::glyphs::glyph_badge(
                                self.gamepad_family,
                                crate::gamepad::Pad::LT,
                            ))
                        })
                        .child(
                            header::button("stats-prev", "back", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.step_statistics_period(-1, cx);
                                },
                            )),
                        )
                        .child(
                            div()
                                .px(rems(0.55))
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(stats.label.clone()),
                        )
                        .child(
                            header::button("stats-next", "next", false)
                                .when(!can_step_forward, |d| d.opacity(0.3).cursor_default())
                                .when(can_step_forward, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.step_statistics_period(1, cx);
                                    }))
                                }),
                        )
                        .when(self.console_mode, |d| {
                            d.child(
                                div()
                                    .when(!can_step_forward, |d| d.opacity(0.35))
                                    .child(crate::console::glyphs::glyph_badge(
                                        self.gamepad_family,
                                        crate::gamepad::Pad::RT,
                                    )),
                            )
                        }),
                )
            });

        let current_year = date_year(today);
        let steam_years = steam_replay_years(current_year);
        let cached_steam = self.backend.any_cached_steam_replay(current_year);
        let current_year_review = self.backend.year_in_review(current_year, &self.game_title_map());

        let steam_card_covers: Vec<Option<Arc<RenderImage>>> = if let Some(sr) = &cached_steam {
            sr.top_games
                .iter()
                .take(3)
                .map(|g| self.game_cover_image(&format!("steam:{}", g.appid)))
                .collect()
        } else {
            stats
                .top_games
                .iter()
                .filter(|g| g.game_key.starts_with("steam:"))
                .take(3)
                .map(|g| self.game_cover_image(&g.game_key))
                .collect()
        };
        let raesir_card_covers: Vec<Option<Arc<RenderImage>>> = current_year_review
            .top_games
            .iter()
            .take(3)
            .map(|g| self.game_cover_image(&g.game_key))
            .collect();

        let top_bar = self.overview_top_bar(period_controls, window, cx);

        let recaps_strip = self.recap_launcher_cards(
            current_year,
            cached_steam.as_ref(),
            &steam_years,
            steam_card_covers,
            &current_year_review,
            &available_years,
            raesir_card_covers,
            cx,
        );

        let dash_epoch = (period as usize) * 10_000 + (stats.year.unsigned_abs() as usize) * 32;

        div()
            .id("stats-dashboard-fullscreen")
            .track_focus(&focus)
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.dismiss_statistics(cx);
                    cx.stop_propagation();
                }
            }))
            .child(fullscreen_backdrop(blurred_backdrop, 0x0b0f12d4, 0x070a0cf4))
            .child(
                div()
                    .id("stats-dashboard-scroll")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .pt(rems(5.2))
                    .pb(rems(3.5))
                    .px(rems(2.8))
                    .child(
                        div()
                            .w_full()
                            .max_w(rems(108.))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap(rems(3.2))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_end()
                                    .justify_between()
                                    .gap(rems(2.5))
                                    .child(animated_entrance(
                                        ("dash-hero", dash_epoch),
                                        0,
                                        480,
                                        16.,
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.25))
                                            .child(
                                                div()
                                                    .text_size(rems(1.45))
                                                    .text_color(rgb(theme::ACCENT))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(stats.label.clone()),
                                            )
                                            .child(animated_count_div(
                                                ("dash-hero-hrs", dash_epoch),
                                                stats.total_seconds,
                                                30,
                                                860,
                                                7.4,
                                                Some(7.4),
                                                theme::TEXT_HI,
                                                format_hours,
                                            )),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(rems(3.6))
                                            .pb(rems(0.4))
                                            .when(stats.session_count > 0, |d| {
                                                d.child(animated_stat_figure(
                                                    ("dash-sess", dash_epoch),
                                                    stats.session_count as u64,
                                                    "Sessions",
                                                    None,
                                                    80,
                                                    |n| n.to_string(),
                                                ))
                                            })
                                            .when(stats.unique_games > 0, |d| {
                                                d.child(animated_stat_figure(
                                                    ("dash-games", dash_epoch),
                                                    stats.unique_games as u64,
                                                    "Games",
                                                    None,
                                                    140,
                                                    |n| n.to_string(),
                                                ))
                                            })
                                            .when(stats.active_days > 0, |d| {
                                                d.child(animated_stat_figure(
                                                    ("dash-days", dash_epoch),
                                                    stats.active_days as u64,
                                                    "Active days",
                                                    None,
                                                    200,
                                                    |n| n.to_string(),
                                                ))
                                            })
                                            .when(stats.streaks.longest_days > 0, |d| {
                                                d.child(animated_stat_figure(
                                                    ("dash-strk", dash_epoch),
                                                    u64::from(stats.streaks.longest_days),
                                                    "Best streak",
                                                    Some(theme::ACCENT),
                                                    260,
                                                    |n| format!("{n}d"),
                                                ))
                                            }),
                                    ),
                            )
                            .child(recaps_strip)
                            .when(max_bucket > 0 && !skyline_bars.is_empty(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.85))
                                        .child(
                                            div()
                                                .flex()
                                                .items_baseline()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(rems(1.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(theme::TEXT_HI))
                                                        .child("Activity"),
                                                )
                                                .when_some(
                                                    hovered_bar
                                                        .and_then(|idx| stats.buckets.get(idx))
                                                        .map(|b| {
                                                            format!(
                                                                "{} · {}",
                                                                b.detail_label,
                                                                format_duration(b.seconds)
                                                            )
                                                        })
                                                        .or_else(|| {
                                                            stats
                                                                .peak_bucket_label
                                                                .as_ref()
                                                                .map(|peak| format!("Peak {peak}"))
                                                        }),
                                                    |d, note| {
                                                        d.child(
                                                            div()
                                                                .text_size(rems(1.18))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(theme::TEXT_MID))
                                                                .child(note),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child(animated_skyline(
                                            ("dash-skyline", dash_epoch),
                                            skyline_bars,
                                            10.5,
                                            theme::ACCENT,
                                            hovered_bar,
                                            cx.weak_entity(),
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_start()
                                    .gap(rems(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(1.1))
                                            .child(
                                                div()
                                                    .text_size(rems(1.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(theme::TEXT_HI))
                                                    .child("Top games"),
                                            )
                                            .child(if stats.top_games.is_empty() {
                                                div()
                                                    .text_size(rems(1.15))
                                                    .text_color(rgb(theme::TEXT_MID))
                                                    .child("No recorded playtime in this period.")
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(rems(0.95))
                                                    .children(
                                                        stats.top_games.iter().take(6).enumerate().map(
                                                            |(idx, game)| {
                                                                let ratio =
                                                                    game.total_seconds as f32
                                                                        / max_game_secs as f32;
                                                                let cover = cover_map
                                                                    .get(&game.game_key)
                                                                    .cloned();
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(rems(0.9))
                                                                    .child(poster_art(
                                                                        cover, 2.6, 3.6, 0.45, None,
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .child(
                                                                                animated_meter_bar(
                                                                                    (
                                                                                        "dash-game",
                                                                                        dash_epoch
                                                                                            + idx,
                                                                                    ),
                                                                                    game.title
                                                                                        .clone(),
                                                                                    format_duration(
                                                                                        game.total_seconds,
                                                                                    ),
                                                                                    ratio,
                                                                                    if idx == 0 {
                                                                                        theme::ACCENT
                                                                                    } else {
                                                                                        0xb8c9c0
                                                                                    },
                                                                                    (idx as u64)
                                                                                        * 50,
                                                                                    false,
                                                                                    Some((
                                                                                        game.title
                                                                                            .clone(),
                                                                                        Some((
                                                                                            format_duration(
                                                                                                game.total_seconds,
                                                                                            ),
                                                                                            theme::ACCENT_HI,
                                                                                        )),
                                                                                        vec![format!(
                                                                                            "{:.1}% of period",
                                                                                            game.share * 100.
                                                                                        )],
                                                                                    )),
                                                                                ),
                                                                            ),
                                                                    )
                                                            },
                                                        ),
                                                    )
                                                    .into_any_element()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w(rems(22.))
                                            .flex_none()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(2.))
                                            .child(self.yearly_goal_section(
                                                review_year,
                                                stats.yearly_goal.as_ref(),
                                                goal_picker_open,
                                                &year_candidates,
                                                cx,
                                            ))
                                            .when(!stats.milestones.is_empty(), |d| {
                                                d.child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(rems(0.6))
                                                        .child(
                                                            div()
                                                                .text_size(rems(1.4))
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(rgb(theme::TEXT_HI))
                                                                .child("Milestones"),
                                                        )
                                                        .children(stats.milestones.iter().take(5).map(|m| {
                                                            div()
                                                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                                .text_color(rgb(theme::TEXT_MID))
                                                                .child(m.label.clone())
                                                        })),
                                                )
                                            }),
                                    ),
                            ),
                    ),
            )
            .child(top_bar)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn recap_launcher_cards(
        &self,
        current_year: i32,
        cached_steam: Option<&raesir_backend::steam::replay::SteamReplay>,
        steam_years: &[i32],
        steam_covers: Vec<Option<Arc<RenderImage>>>,
        raesir_review: &YearInReview,
        raesir_years: &[i32],
        raesir_covers: Vec<Option<Arc<RenderImage>>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let steam_summary = cached_steam
            .map(|r| {
                let top = r
                    .top_games
                    .first()
                    .map(|g| format!(" · {}", g.title))
                    .unwrap_or_default();
                format!(
                    "{} · {} games{top}",
                    format_hours(r.total_seconds),
                    r.games_played
                )
            })
            .unwrap_or_else(|| "Playtime, platforms, tags & top games".into());

        let raesir_summary = if raesir_review.total_seconds > 0 {
            let top = raesir_review
                .top_game
                .as_ref()
                .map(|g| format!(" · {}", g.title))
                .unwrap_or_default();
            format!(
                "{} · {} games{top}",
                format_hours(raesir_review.total_seconds),
                raesir_review.unique_games
            )
        } else {
            "Across every store in your library".into()
        };

        let poster_stack = |covers: Vec<Option<Arc<RenderImage>>>| {
            div()
                .relative()
                .w(rems(16.5))
                .h_full()
                .flex_none()
                .when_some(covers.get(2).cloned(), |d, img_opt| {
                    d.child(
                        div()
                            .absolute()
                            .right(rems(0.2))
                            .bottom(rems(-1.5))
                            .opacity(0.68)
                            .child(poster_art(img_opt, 7.6, 11.2, 0.85, None)),
                    )
                })
                .when_some(covers.get(1).cloned(), |d, img_opt| {
                    d.child(
                        div()
                            .absolute()
                            .right(rems(3.8))
                            .bottom(rems(-1.0))
                            .opacity(0.86)
                            .child(poster_art(img_opt, 8.2, 12.2, 0.9, None)),
                    )
                })
                .when_some(covers.first().cloned(), |d, img_opt| {
                    d.child(
                        div()
                            .absolute()
                            .right(rems(7.4))
                            .bottom(rems(-0.4))
                            .child(poster_art(img_opt, 9.0, 13.4, 1.0, None)),
                    )
                })
        };

        let steam_card = div()
            .id("launch-card-steam-replay")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h(rems(15.5))
            .rounded(rems(2.0))
            .overflow_hidden()
            .cursor_pointer()
            .bg(rgba(0x162b3d96))
            .hover(|s| s.bg(rgba(0x1d384fba)))
            .px(rems(1.65))
            .py(rems(1.5))
            .flex()
            .items_stretch()
            .justify_between()
            .gap(rems(1.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_steam_replay(current_year, false, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(rems(0.85))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .min_w_0()
                                    .child(icon("steam").size(rems(1.55)).flex_none().text_color(rgb(0x66c0f4)))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(rems(1.65))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child("Steam Replay"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(rems(1.2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xc6dfef))
                                    .truncate()
                                    .child(steam_summary),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(rems(0.5))
                            .children(steam_years.iter().take(5).copied().map(|yr| {
                                let is_latest = yr == current_year;
                                div()
                                    .id(("card-steam-year", yr as usize))
                                    .px(rems(0.95))
                                    .py(rems(0.42))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .font_weight(if is_latest {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if is_latest {
                                        rgba(0x66c0f44a)
                                    } else {
                                        rgba(0xffffff16)
                                    })
                                    .text_color(if is_latest {
                                        rgb(theme::TEXT_HI)
                                    } else {
                                        rgb(0xc8dceb)
                                    })
                                    .hover(|s| {
                                        s.bg(rgba(0x66c0f470)).text_color(rgb(theme::TEXT_HI))
                                    })
                                    .child(yr.to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_steam_replay(yr, false, cx);
                                    }))
                            })),
                    ),
            )
            .when(!steam_covers.is_empty(), |d| d.child(poster_stack(steam_covers)));

        let raesir_card = div()
            .id("launch-card-year-in-review")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h(rems(15.5))
            .rounded(rems(2.0))
            .overflow_hidden()
            .cursor_pointer()
            .bg(rgba(0x2e1f1c96))
            .hover(|s| s.bg(rgba(0x3d2925ba)))
            .px(rems(1.65))
            .py(rems(1.5))
            .flex()
            .items_stretch()
            .justify_between()
            .gap(rems(1.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_year_in_review(current_year, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(rems(0.85))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .min_w_0()
                                    .child(
                                        icon("star")
                                            .size(rems(1.5))
                                            .flex_none()
                                            .text_color(rgb(theme::ACCENT)),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(rems(1.65))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child("Year in review"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(rems(1.2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xe8d4ce))
                                    .truncate()
                                    .child(raesir_summary),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(rems(0.5))
                            .children(raesir_years.iter().take(5).copied().map(|yr| {
                                let is_latest = yr == current_year;
                                div()
                                    .id(("card-raesir-year", yr as usize))
                                    .px(rems(0.95))
                                    .py(rems(0.42))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .font_weight(if is_latest {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if is_latest {
                                        rgba(theme::ACCENT_HOVER)
                                    } else {
                                        rgba(0xffffff16)
                                    })
                                    .text_color(if is_latest {
                                        rgb(theme::TEXT_HI)
                                    } else {
                                        rgb(0xe0cdc7)
                                    })
                                    .hover(|s| {
                                        s.bg(rgba(0xd8887666)).text_color(rgb(theme::TEXT_HI))
                                    })
                                    .child(yr.to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_year_in_review(yr, cx);
                                    }))
                            })),
                    ),
            )
            .when(!raesir_covers.is_empty(), |d| d.child(poster_stack(raesir_covers)));

        div()
            .w_full()
            .flex()
            .gap(rems(2.))
            .child(steam_card)
            .child(raesir_card)
    }

    fn yearly_goal_section(
        &self,
        year: i32,
        goal: Option<&GoalProgress>,
        picker_open: bool,
        candidates: &[(String, String, bool)],
        cx: &mut Context<Self>,
    ) -> Div {
        let beaten = goal.map_or(0, |g| g.beaten_count);
        let target = goal.map_or(0, |g| g.target);
        let pct = if target > 0 {
            (beaten as f32 / target as f32).clamp(0., 1.)
        } else {
            0.
        };
        div()
            .flex()
            .flex_col()
            .gap(rems(0.8))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_size(rems(1.4))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_HI))
                            .child(format!("{year} goal")),
                    )
                    .child(
                        div()
                            .id("toggle-goal-picker")
                            .cursor_pointer()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::ACCENT))
                            .hover(|s| s.text_color(rgb(theme::ACCENT_HI)))
                            .child(if picker_open { "Done" } else { "Edit" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(state) = this.stats_modal.as_mut() {
                                    state.goal_picker_open = !state.goal_picker_open;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_size(rems(2.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_HI))
                            .child(if target > 0 {
                                format!("{beaten} / {target}")
                            } else {
                                format!("{beaten} beaten")
                            }),
                    )
                    .when(target > 0, |d| {
                        d.child(
                            div()
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .text_color(rgb(theme::TEXT_MID))
                                .child(format!("{:.0}%", pct * 100.)),
                        )
                    }),
            )
            .when(target > 0, |d| {
                d.child(animated_progress_line(
                    ("dash-goal-bar", (year as usize) * 100 + target as usize + beaten as usize),
                    pct,
                    0.55,
                    theme::ACCENT,
                ))
            })
            .when(picker_open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.45))
                        .pt(rems(0.25))
                        .children([6u32, 12, 24, 36].into_iter().map(|preset| {
                            let active = target == preset;
                            div()
                                .id(("goal-preset", preset as usize))
                                .px(rems(0.7))
                                .py(rems(0.28))
                                .rounded_full()
                                .cursor_pointer()
                                .bg(if active {
                                    rgba(theme::ACCENT_SOFT)
                                } else {
                                    rgba(0xffffff14)
                                })
                                .text_color(if active {
                                    rgb(theme::ACCENT)
                                } else {
                                    rgb(theme::TEXT_MID)
                                })
                                .hover(|s| s.bg(rgba(0xffffff24)).text_color(rgb(theme::TEXT_HI)))
                                .child(preset.to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_yearly_goal_target(year, Some(preset), cx);
                                }))
                        }))
                        .when(target > 0, |d| {
                            d.child(
                                div()
                                    .id("goal-clear")
                                    .px(rems(0.7))
                                    .py(rems(0.28))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .bg(rgba(0xffffff10))
                                    .text_color(rgb(theme::TEXT_DIM))
                                    .hover(|s| s.bg(rgba(0xffffff20)).text_color(rgb(theme::TEXT_HI)))
                                    .child("Clear")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_yearly_goal_target(year, None, cx);
                                    })),
                            )
                        }),
                )
                .when(!candidates.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.25))
                            .pt(rems(0.3))
                            .children(candidates.iter().take(8).enumerate().map(
                                |(idx, (key, title, is_beaten))| {
                                    let key = key.clone();
                                    let checked = *is_beaten;
                                    div()
                                        .id(("goal-game", idx))
                                        .px(rems(0.55))
                                        .py(rems(0.35))
                                        .rounded(rems(0.55))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.5))
                                        .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                .text_color(if checked {
                                                    rgb(theme::TEXT_HI)
                                                } else {
                                                    rgb(theme::TEXT_MID)
                                                })
                                                .child(title.clone()),
                                        )
                                        .child(
                                            icon("check")
                                                .size(rems(0.95))
                                                .text_color(if checked {
                                                    rgb(theme::ACCENT)
                                                } else {
                                                    rgb(0xffffff28)
                                                }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_statistics_beaten(year, key.clone(), cx);
                                        }))
                                },
                            )),
                    )
                })
            })
    }

    fn year_in_review_fullscreen(
        &mut self,
        year: i32,
        slide: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.stats_modal.as_ref() else {
            return div().into_any_element();
        };
        let review = state
            .review
            .clone()
            .unwrap_or_else(|| self.backend.year_in_review(year, &self.game_title_map()));
        let focus = state.focus.clone();
        let exporting = state.exporting;
        let hovered_bar = state.hovered_bar;
        let hovered_donut = state.hovered_donut;

        let backdrop_key = match slide {
            0 | 1 | 4 => review.top_games.first().map(|g| g.game_key.clone()),
            2 => review
                .top_games
                .get(1)
                .or_else(|| review.top_games.first())
                .map(|g| g.game_key.clone()),
            _ => review
                .top_games
                .get(2)
                .or_else(|| review.top_games.first())
                .map(|g| g.game_key.clone()),
        };
        let blurred_backdrop = backdrop_key
            .as_deref()
            .and_then(|key| self.blurred_cover_for_game(key));

        let covers: HashMap<String, Arc<RenderImage>> = review
            .top_games
            .iter()
            .take(5)
            .filter_map(|g| {
                self.game_cover_image(&g.game_key)
                    .map(|img| (g.game_key.clone(), img))
            })
            .collect();

        let epoch = (year.unsigned_abs() as usize) * 16 + slide;
        let stage_body = match slide {
            0 => raesir_chapter_overview(&review, &covers, epoch),
            1 => raesir_chapter_top_game(&review, &covers, epoch),
            2 => raesir_chapter_top_five(&review, &covers, epoch),
            3 => raesir_chapter_rhythm(&review, epoch, hovered_bar, hovered_donut, cx),
            _ => raesir_chapter_collage(&review, &covers, exporting, epoch, cx),
        };

        let top_bar = self.minimal_replay_top_bar(window, cx);

        div()
            .id("year-in-review-fullscreen")
            .track_focus(&focus)
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "left" => {
                        if this
                            .stats_modal
                            .as_mut()
                            .is_some_and(|s| s.step_review_slide(-1))
                        {
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }
                    "right" => {
                        if this
                            .stats_modal
                            .as_mut()
                            .is_some_and(|s| s.step_review_slide(1))
                        {
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.dismiss_statistics(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(fullscreen_backdrop(blurred_backdrop, 0x101312d0, 0x080b0af2))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .pt(rems(4.2))
                    .pb(rems(1.6))
                    .px(rems(2.8))
                    .child(
                        div()
                            .id("yr-stage-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .max_w(rems(108.))
                            .mx_auto()
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .w_full()
                                    .min_h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(stage_body),
                            ),
                    )
                    .child(chapter_scrubber(slide, theme::ACCENT, cx)),
            )
            .child(top_bar)
            .into_any_element()
    }
}

fn raesir_chapter_overview(
    review: &YearInReview,
    covers: &HashMap<String, Arc<RenderImage>>,
    epoch: usize,
) -> Div {
    let fan: Vec<Option<Arc<RenderImage>>> = review
        .top_games
        .iter()
        .take(3)
        .map(|g| covers.get(&g.game_key).cloned())
        .collect();

    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(4.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(rems(1.6))
                .child(animated_entrance(
                    ("yr-ov-hero", epoch),
                    0,
                    560,
                    24.,
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.4))
                        .child(
                            div()
                                .text_size(rems(1.65))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT))
                                .child(format!("{} in review", review.year)),
                        )
                        .child(animated_count_div(
                            ("yr-ov-hrs", epoch),
                            review.total_seconds,
                            40,
                            920,
                            8.6,
                            Some(8.6),
                            theme::TEXT_HI,
                            format_hours,
                        )),
                ))
                .child(animated_entrance(
                    ("yr-ov-figs", epoch),
                    120,
                    580,
                    20.,
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(3.8))
                        .pt(rems(1.))
                        .when(review.unique_games > 0, |d| {
                            d.child(animated_stat_figure(
                                ("yr-ov-games", epoch),
                                review.unique_games as u64,
                                "Games",
                                None,
                                120,
                                |n| n.to_string(),
                            ))
                        })
                        .when(review.session_count > 0, |d| {
                            d.child(animated_stat_figure(
                                ("yr-ov-sess", epoch),
                                review.session_count as u64,
                                "Sessions",
                                None,
                                180,
                                |n| n.to_string(),
                            ))
                        })
                        .when(review.active_days > 0, |d| {
                            d.child(animated_stat_figure(
                                ("yr-ov-days", epoch),
                                review.active_days as u64,
                                "Active days",
                                None,
                                240,
                                |n| n.to_string(),
                            ))
                        })
                        .when(review.longest_streak_days > 0, |d| {
                            d.child(animated_stat_figure(
                                ("yr-ov-strk", epoch),
                                u64::from(review.longest_streak_days),
                                "Streak",
                                Some(theme::ACCENT),
                                300,
                                |n| format!("{n}d"),
                            ))
                        })
                        .when(review.achievements_unlocked > 0, |d| {
                            d.child(animated_stat_figure(
                                ("yr-ov-ach", epoch),
                                u64::from(review.achievements_unlocked),
                                "Achievements",
                                Some(theme::ACCENT_HI),
                                360,
                                |n| n.to_string(),
                            ))
                        }),
                )),
        )
        .when(!fan.is_empty(), |d| {
            d.child(animated_entrance(
                ("yr-ov-fan", epoch),
                90,
                680,
                30.,
                div()
                    .relative()
                    .w(rems(32.))
                    .h(rems(26.5))
                    .flex_none()
                    .when_some(fan.get(2).cloned(), |d, img_opt| {
                        d.child(
                            div()
                                .absolute()
                                .right_0()
                                .top(rems(3.4))
                                .opacity(0.72)
                                .child(poster_art(img_opt, 14., 20.8, 1.5, None)),
                        )
                    })
                    .when_some(fan.get(1).cloned(), |d, img_opt| {
                        d.child(
                            div()
                                .absolute()
                                .left(rems(8.2))
                                .top(rems(1.7))
                                .opacity(0.88)
                                .child(poster_art(img_opt, 15.2, 22.6, 1.6, None)),
                        )
                    })
                    .when_some(fan.first().cloned(), |d, img_opt| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .child(poster_art(
                                    img_opt,
                                    17.,
                                    25.2,
                                    1.8,
                                    Some(("yr-ov-sheen", epoch).into()),
                                )),
                        )
                    }),
            ))
        })
}

fn raesir_chapter_top_game(
    review: &YearInReview,
    covers: &HashMap<String, Arc<RenderImage>>,
    epoch: usize,
) -> Div {
    let Some(top) = &review.top_game else {
        return div()
            .text_size(rems(2.2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::TEXT_MID))
            .child("Your #1 game awaits");
    };
    let cover = covers.get(&top.game_key).cloned();
    let share_pct = (top.share * 100.).round() as u32;

    div()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(rems(6.))
        .child(animated_entrance(
            ("yr-top1-poster", epoch),
            0,
            600,
            26.,
            poster_art(cover, 20.5, 30.5, 2.0, Some(("yr-top1-sheen", epoch).into())),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .max_w(rems(46.))
                .flex()
                .flex_col()
                .gap(rems(2.6))
                .child(animated_entrance(
                    ("yr-top1-title", epoch),
                    80,
                    560,
                    18.,
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.5))
                        .child(
                            div()
                                .text_size(rems(1.6))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT))
                                .child(format!("#1 in {}", review.year)),
                        )
                        .child(
                            div()
                                .text_size(rems(5.0))
                                .line_height(rems(5.2))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .whitespace_normal()
                                .child(top.title.clone()),
                        ),
                ))
                .child(animated_entrance(
                    ("yr-top1-ring", epoch),
                    150,
                    660,
                    18.,
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(3.5))
                        .child(animated_donut_ring(
                            ("yr-top1-donut", epoch),
                            ("yr-top1-pct", epoch),
                            13.5,
                            22.,
                            vec![DonutSegment {
                                fraction: top.share.clamp(0., 1.),
                                color: theme::ACCENT,
                            }],
                            share_pct,
                            "of year".into(),
                            None,
                            None,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(1.5))
                                .child(animated_stat_figure(
                                    ("yr-top1-hrs", epoch),
                                    top.total_seconds,
                                    "Total playtime",
                                    Some(theme::ACCENT_HI),
                                    100,
                                    format_hours,
                                ))
                                .when(top.session_count > 0, |d| {
                                    d.child(animated_stat_figure(
                                        ("yr-top1-sess", epoch),
                                        top.session_count as u64,
                                        "Sessions",
                                        None,
                                        180,
                                        |n| n.to_string(),
                                    ))
                                }),
                        ),
                )),
        )
}

fn raesir_chapter_top_five(
    review: &YearInReview,
    covers: &HashMap<String, Arc<RenderImage>>,
    epoch: usize,
) -> Div {
    let max_secs = review
        .top_games
        .first()
        .map_or(1, |g| g.total_seconds.max(1));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(2.6))
        .child(animated_entrance(
            ("yr-top5-head", epoch),
            0,
            480,
            14.,
            div()
                .text_size(rems(3.2))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(format!("Top games of {}", review.year)),
        ))
        .child(if review.top_games.is_empty() {
            div()
                .text_size(rems(1.2))
                .text_color(rgb(theme::TEXT_DIM))
                .child("No games played yet this year.")
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .items_end()
                .gap(rems(2.4))
                .children(review.top_games.iter().take(5).enumerate().map(|(idx, game)| {
                    let ratio = (game.total_seconds as f32 / max_secs as f32).clamp(0.08, 1.);
                    let cover = covers.get(&game.game_key).cloned();
                    let accent = if idx == 0 {
                        theme::ACCENT
                    } else if idx == 1 {
                        0x66c0f4
                    } else {
                        0xb8c9c0
                    };
                    let poster_h = if idx == 0 { 22.5 } else { 19.5 };
                    let mut tip_details = vec![format!("{:.1}% of year", game.share * 100.)];
                    if game.session_count > 0 {
                        tip_details.push(format!("{} sessions", game.session_count));
                    }
                    animated_entrance(
                        ("yr-top5-card", epoch * 8 + idx),
                        (idx as u64) * 70,
                        560,
                        24.,
                        div()
                            .id(("yr-top5-hover", idx))
                            .flex_1()
                            .min_w_0()
                            .p(rems(0.55))
                            .m(rems(-0.55))
                            .rounded(rems(1.6))
                            .hover(|s| s.bg(rgba(0xffffff0e)))
                            .tooltip(stats_tooltip_builder(
                                game.title.clone(),
                                Some((format_duration(game.total_seconds), accent)),
                                tip_details,
                            ))
                            .flex()
                            .flex_col()
                            .gap(rems(1.0))
                            .child(
                                div()
                                    .w_full()
                                    .h(rems(poster_h))
                                    .rounded(rems(1.35))
                                    .overflow_hidden()
                                    .bg(rgba(0xffffff0c))
                                    .shadow(vec![BoxShadow {
                                        color: rgba(0x00000088).into(),
                                        offset: point(px(0.), px(14.)),
                                        blur_radius: px(32.),
                                        spread_radius: px(0.),
                                        inset: false,
                                    }])
                                    .when_some(cover, |d, img_data| {
                                        d.child(
                                            img(img_data)
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .justify_between()
                                    .gap(rems(0.4))
                                    .child(
                                        div()
                                            .text_size(rems(1.55))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(accent))
                                            .child(format!("#{}", idx + 1)),
                                    )
                                    .child(animated_count_div(
                                        ("yr-top5-hrs", epoch * 8 + idx),
                                        game.total_seconds,
                                        (idx as u64) * 70 + 80,
                                        720,
                                        1.3,
                                        None,
                                        theme::TEXT_HI,
                                        format_duration,
                                    )),
                            )
                            .child(animated_meter_bar(
                                ("yr-top5-bar", epoch * 8 + idx),
                                game.title.clone(),
                                format!("{:.0}%", game.share * 100.),
                                ratio,
                                accent,
                                (idx as u64) * 70 + 120,
                                false,
                                None,
                            )),
                    )
                }))
                .into_any_element()
        })
}

const STORE_COLORS: [u32; 6] = [
    theme::ACCENT,
    0x66c0f4,
    0x89d6b3,
    0xe8c47a,
    0xa89cf0,
    0x7fd4d4,
];

fn raesir_chapter_rhythm(
    review: &YearInReview,
    epoch: usize,
    hovered_bar: Option<usize>,
    hovered_donut: Option<usize>,
    cx: &mut Context<Launcher>,
) -> Div {
    let max_secs = review
        .monthly_buckets
        .iter()
        .map(|b| b.seconds)
        .max()
        .unwrap_or(0);
    let bars: Vec<SkylineBar> = review
        .monthly_buckets
        .iter()
        .map(|b| {
            let is_peak = max_secs > 0 && b.seconds == max_secs;
            let dur = format_duration(b.seconds);
            let mut details = Vec::new();
            if b.sessions > 0 {
                details.push(format!(
                    "{} {}",
                    b.sessions,
                    if b.sessions == 1 { "session" } else { "sessions" }
                ));
            }
            SkylineBar {
                label: b.label.clone(),
                value: b.seconds,
                highlight: is_peak,
                peak_note: is_peak.then(|| dur.clone()),
                value_note: (b.seconds > 0).then(|| dur.clone()),
                tooltip_title: format!("{} {}", b.detail_label, review.year),
                tooltip_value: if b.seconds > 0 {
                    dur
                } else {
                    "No playtime".into()
                },
                tooltip_details: details,
            }
        })
        .collect();

    let header_note: Option<String> = hovered_bar
        .and_then(|idx| review.monthly_buckets.get(idx))
        .map(|b| {
            let dur = format_duration(b.seconds);
            if b.sessions > 0 {
                format!("{} · {dur} · {} sess.", b.detail_label, b.sessions)
            } else {
                format!("{} · {dur}", b.detail_label)
            }
        })
        .or_else(|| {
            review
                .peak_month
                .as_ref()
                .map(|(month, secs)| format!("Peak {month} · {}", format_duration(*secs)))
        });

    let total_store_pct: f32 = review
        .store_breakdown
        .iter()
        .map(|s| s.share_pct)
        .sum::<f32>()
        .max(1.);
    let store_segments: Vec<DonutSegment> = review
        .store_breakdown
        .iter()
        .enumerate()
        .map(|(i, s)| DonutSegment {
            fraction: s.share_pct / total_store_pct,
            color: STORE_COLORS[i % STORE_COLORS.len()],
        })
        .collect();
    let top_store = review.store_breakdown.first();
    let active_donut_override = hovered_donut
        .and_then(|idx| review.store_breakdown.get(idx))
        .map(|s| (s.share_pct.round() as u32, s.name.clone()));
    let max_genre_secs = review.top_genres.first().map_or(1, |(_, s)| (*s).max(1));
    let has_lower_grid = !store_segments.is_empty() || !review.top_genres.is_empty();
    let weak = cx.weak_entity();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(1.8))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(rems(0.65))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .child(
                            div()
                                .text_size(rems(2.3))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(if review.peak_weekday.is_some() {
                                    review.time_of_day_label.clone()
                                } else {
                                    "Playtime rhythm".into()
                                }),
                        )
                        .when_some(header_note, |d, note| {
                            d.child(
                                div()
                                    .text_size(rems(1.22))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::ACCENT))
                                    .child(note),
                            )
                        }),
                )
                .child(animated_skyline(
                    ("yr-skyline", epoch),
                    bars,
                    10.2,
                    theme::ACCENT,
                    hovered_bar,
                    weak.clone(),
                )),
        )
        .when(has_lower_grid, |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(rems(5.))
                    .when(!store_segments.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(rems(2.4))
                                .child(animated_donut_ring(
                                    ("yr-store-donut", epoch),
                                    ("yr-store-pct", epoch),
                                    12.2,
                                    19.,
                                    store_segments,
                                    top_store.map_or(0, |s| s.share_pct.round() as u32),
                                    top_store.map(|s| s.name.clone()).unwrap_or_default(),
                                    hovered_donut,
                                    active_donut_override,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.5))
                                        .children(
                                            review.store_breakdown.iter().take(5).enumerate().map(
                                                |(i, s)| {
                                                    let color = STORE_COLORS[i % STORE_COLORS.len()];
                                                    let row_weak = weak.clone();
                                                    let active = hovered_donut == Some(i);
                                                    div()
                                                        .id(("yr-store-row", i))
                                                        .px(rems(0.65))
                                                        .py(rems(0.35))
                                                        .mx(rems(-0.65))
                                                        .rounded(rems(0.75))
                                                        .bg(if active {
                                                            rgba(0xffffff14)
                                                        } else {
                                                            rgba(0xffffff00)
                                                        })
                                                        .hover(|s| s.bg(rgba(0xffffff14)))
                                                        .on_hover(move |entered, _, cx| {
                                                            let _ = row_weak.update(cx, |this, cx| {
                                                                if let Some(st) =
                                                                    this.stats_modal.as_mut()
                                                                {
                                                                    if *entered {
                                                                        st.hovered_donut = Some(i);
                                                                    } else if st.hovered_donut
                                                                        == Some(i)
                                                                    {
                                                                        st.hovered_donut = None;
                                                                    }
                                                                    cx.notify();
                                                                }
                                                            });
                                                        })
                                                        .tooltip(stats_tooltip_builder(
                                                            s.name.clone(),
                                                            Some((format_duration(s.seconds), color)),
                                                            vec![format!(
                                                                "{:.1}% · {} {}",
                                                                s.share_pct,
                                                                s.games,
                                                                if s.games == 1 {
                                                                    "game"
                                                                } else {
                                                                    "games"
                                                                }
                                                            )],
                                                        ))
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(rems(1.))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(rems(0.65))
                                                                .child(
                                                                    div()
                                                                        .size(rems(0.72))
                                                                        .rounded_full()
                                                                        .bg(rgb(color)),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(rems(1.3))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            theme::TEXT_HI,
                                                                        ))
                                                                        .child(s.name.clone()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(rems(1.2))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(theme::TEXT_MID))
                                                                .child(format!(
                                                                    "{:.0}% · {} {}",
                                                                    s.share_pct,
                                                                    s.games,
                                                                    if s.games == 1 {
                                                                        "game"
                                                                    } else {
                                                                        "games"
                                                                    }
                                                                )),
                                                        )
                                                },
                                            ),
                                        )
                                        .when_some(review.peak_weekday.as_ref(), |d, (day, _)| {
                                            d.child(
                                                div()
                                                    .pt(rems(0.2))
                                                    .text_size(rems(1.15))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::TEXT_MID))
                                                    .child(format!("Favorite day · {day}")),
                                            )
                                        }),
                                ),
                        )
                    })
                    .when(!review.top_genres.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(rems(0.6))
                                .children(review.top_genres.iter().take(5).enumerate().map(
                                    |(idx, (name, secs))| {
                                        let ratio =
                                            (*secs as f32 / max_genre_secs as f32).clamp(0.12, 1.);
                                        let color = if idx == 0 {
                                            theme::ACCENT
                                        } else if idx == 1 {
                                            0x66c0f4
                                        } else {
                                            0xb0c2ba
                                        };
                                        let dur = format_duration(*secs);
                                        animated_meter_bar(
                                            ("yr-genre-bar", epoch * 8 + idx),
                                            name.clone(),
                                            dur.clone(),
                                            ratio,
                                            color,
                                            (idx as u64) * 55,
                                            true,
                                            Some((
                                                name.clone(),
                                                Some((dur, color)),
                                                vec![format!(
                                                    "Across cached {} games",
                                                    review.year
                                                )],
                                            )),
                                        )
                                    },
                                )),
                        )
                    }),
            )
        })
        .when(!has_lower_grid, |d| {
            d.child(
                div()
                    .flex()
                    .gap(rems(4.))
                    .when_some(review.peak_weekday.as_ref(), |d, (day, _)| {
                        d.child(static_stat_figure(day.clone(), "Favorite day", None))
                    })
                    .when(review.longest_streak_days > 0, |d| {
                        d.child(animated_stat_figure(
                            ("yr-rhy-strk", epoch),
                            u64::from(review.longest_streak_days),
                            "Longest streak",
                            Some(theme::ACCENT),
                            120,
                            |n| format!("{n}d"),
                        ))
                    })
                    .when(review.active_days > 0, |d| {
                        d.child(animated_stat_figure(
                            ("yr-rhy-days", epoch),
                            review.active_days as u64,
                            "Active days",
                            None,
                            200,
                            |n| n.to_string(),
                        ))
                    }),
            )
        })
}

fn raesir_chapter_collage(
    review: &YearInReview,
    covers: &HashMap<String, Arc<RenderImage>>,
    exporting: bool,
    epoch: usize,
    cx: &mut Context<Launcher>,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(rems(2.6))
        .when(!review.top_games.is_empty(), |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .gap(rems(2.0))
                    .children(review.top_games.iter().take(5).enumerate().map(|(idx, g)| {
                        let cover = covers.get(&g.game_key).cloned();
                        animated_entrance(
                            ("yr-collage", epoch * 8 + idx),
                            (idx as u64) * 55,
                            520,
                            18.,
                            div()
                                .id(("yr-collage-hover", idx))
                                .flex_1()
                                .min_w_0()
                                .h(rems(19.5))
                                .rounded(rems(1.35))
                                .overflow_hidden()
                                .bg(rgba(0xffffff0c))
                                .tooltip(stats_tooltip_builder(
                                    g.title.clone(),
                                    Some((format_duration(g.total_seconds), theme::ACCENT_HI)),
                                    vec![format!("#{} · {:.1}% of year", idx + 1, g.share * 100.)],
                                ))
                                .shadow(vec![BoxShadow {
                                    color: rgba(0x00000088).into(),
                                    offset: point(px(0.), px(14.)),
                                    blur_radius: px(32.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .when_some(cover, |d, img_data| {
                                    d.child(img(img_data).size_full().object_fit(ObjectFit::Cover))
                                }),
                        )
                    })),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(rems(4.5))
                .child(animated_stat_figure(
                    ("yr-snap-h", epoch),
                    review.total_seconds,
                    "Playtime",
                    Some(theme::ACCENT_HI),
                    80,
                    format_hours,
                ))
                .when(review.unique_games > 0, |d| {
                    d.child(animated_stat_figure(
                        ("yr-snap-g", epoch),
                        review.unique_games as u64,
                        "Games",
                        None,
                        140,
                        |n| n.to_string(),
                    ))
                })
                .when(review.session_count > 0, |d| {
                    d.child(animated_stat_figure(
                        ("yr-snap-s", epoch),
                        review.session_count as u64,
                        "Sessions",
                        None,
                        200,
                        |n| n.to_string(),
                    ))
                })
                .when(review.achievements_unlocked > 0, |d| {
                    d.child(animated_stat_figure(
                        ("yr-snap-a", epoch),
                        u64::from(review.achievements_unlocked),
                        "Achievements",
                        Some(theme::ACCENT),
                        240,
                        |n| n.to_string(),
                    ))
                })
                .when(review.longest_streak_days > 0, |d| {
                    d.child(animated_stat_figure(
                        ("yr-snap-d", epoch),
                        u64::from(review.longest_streak_days),
                        "Streak",
                        None,
                        280,
                        |n| format!("{n}d"),
                    ))
                }),
        )
        .when_some(review.goal_target, |d, target| {
            let pct = (review.beaten_count as f32 / target.max(1) as f32).clamp(0., 1.);
            d.child(
                div()
                    .w(rems(28.))
                    .flex()
                    .flex_col()
                    .gap(rems(0.45))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(rems(1.18))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT_MID))
                            .child(format!("{} goal", review.year))
                            .child(format!("{} / {}", review.beaten_count, target)),
                    )
                    .child(animated_progress_line(
                        ("yr-snap-goal", epoch),
                        pct,
                        0.6,
                        theme::ACCENT,
                    )),
            )
        })
        .child(
            text_button_base(
                "yr-export-png",
                if exporting {
                    "Exporting…"
                } else {
                    "Export PNG card"
                },
            )
            .min_h(rems(3.5))
            .rounded_full()
            .px(rems(1.9))
            .text_size(rems(1.18))
            .bg(rgb(theme::ACCENT))
            .text_color(rgb(0x141010))
            .font_weight(FontWeight::BOLD)
            .hover(|s| s.bg(rgb(theme::ACCENT_HI)))
            .when(!exporting, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.export_year_in_review_png(cx);
                }))
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::{REVIEW_SLIDES, StatsView};

    #[test]
    fn review_slide_navigation_clamps_cleanly() {
        let mut view = StatsView::YearInReview {
            year: 2026,
            slide: 0,
        };
        let step = |view: &mut StatsView, delta: isize| -> bool {
            let slide = match view {
                StatsView::YearInReview { slide, .. } | StatsView::SteamReplay { slide, .. } => {
                    slide
                }
                StatsView::Dashboard => return false,
            };
            let next = (*slide as isize + delta).clamp(0, (REVIEW_SLIDES - 1) as isize) as usize;
            if next != *slide {
                *slide = next;
                true
            } else {
                false
            }
        };
        assert!(!step(&mut view, -1));
        assert!(step(&mut view, 1));
        assert_eq!(
            view,
            StatsView::YearInReview {
                year: 2026,
                slide: 1
            }
        );
        for _ in 0..10 {
            step(&mut view, 1);
        }
        assert_eq!(
            view,
            StatsView::YearInReview {
                year: 2026,
                slide: REVIEW_SLIDES - 1
            }
        );

        let mut steam_view = StatsView::SteamReplay {
            year: 2026,
            slide: 0,
        };
        assert!(!step(&mut steam_view, -1));
        assert!(step(&mut steam_view, 1));
        assert_eq!(
            steam_view,
            StatsView::SteamReplay {
                year: 2026,
                slide: 1
            }
        );
    }
}
