use crate::{
    Launcher, artwork,
    header::Tooltip,
    icons::icon,
    stats_card_export::{extract_rgba, save_share_card},
    views::{modal, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::game_sessions::{
    NaiveDate, PeriodStats, StatsPeriod, YearInReview, format_duration, format_hours, today_utc,
};
use std::{collections::HashMap, sync::Arc};

pub(crate) const REVIEW_SLIDES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatsView {
    Dashboard,
    YearInReview { year: i32, slide: usize },
}

pub(crate) struct StatsModalState {
    pub view: StatsView,
    pub period: StatsPeriod,
    pub anchor: NaiveDate,
    pub stats: PeriodStats,
    pub review: Option<YearInReview>,
    pub available_years: Vec<i32>,
    pub scroll: ScrollHandle,
    pub focus: FocusHandle,
    pub drag_start_x: Option<f32>,
    pub goal_picker_open: bool,
    pub exporting: bool,
    pub blur_cache: HashMap<String, Arc<RenderImage>>,
}

impl StatsModalState {
    pub(crate) fn step_review_slide(&mut self, delta: isize) -> bool {
        let StatsView::YearInReview { slide, .. } = &mut self.view else {
            return false;
        };
        let next = (*slide as isize + delta).clamp(0, (REVIEW_SLIDES - 1) as isize) as usize;
        if next != *slide {
            *slide = next;
            true
        } else {
            false
        }
    }

    pub(crate) fn jump_review_slide(&mut self, index: usize) -> bool {
        let StatsView::YearInReview { slide, .. } = &mut self.view else {
            return false;
        };
        let next = index.min(REVIEW_SLIDES - 1);
        if next != *slide {
            *slide = next;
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
        if stats.total_seconds == 0 {
            let year_stats = self.backend.period_stats(StatsPeriod::Year, today, &titles);
            if year_stats.total_seconds > 0 {
                period = StatsPeriod::Year;
                stats = year_stats;
            } else {
                let all_stats = self.backend.period_stats(StatsPeriod::AllTime, today, &titles);
                if all_stats.total_seconds > 0 {
                    period = StatsPeriod::AllTime;
                    stats = all_stats;
                }
            }
        }
        let available_years = self.backend.available_stat_years();
        self.stats_modal = Some(StatsModalState {
            view: StatsView::Dashboard,
            period,
            anchor: today,
            stats,
            review: None,
            available_years,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            drag_start_x: None,
            goal_picker_open: false,
            exporting: false,
            blur_cache: HashMap::new(),
        });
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
        if matches!(state.view, StatsView::YearInReview { .. }) {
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
        let Some(state) = self.stats_modal.as_mut() else {
            return;
        };
        state.available_years = available_years;
        state.stats = self.backend.period_stats(state.period, state.anchor, &titles);
        if let StatsView::YearInReview { year, .. } = state.view {
            state.review = Some(self.backend.year_in_review(year, &titles));
        }
        cx.notify();
    }

    fn set_statistics_period(&mut self, period: StatsPeriod, cx: &mut Context<Self>) {
        let titles = self.game_title_map();
        let Some(state) = self.stats_modal.as_mut() else {
            return;
        };
        state.period = period;
        state.anchor = today_utc();
        state.stats = self.backend.period_stats(period, state.anchor, &titles);
        cx.notify();
    }

    fn step_statistics_period(&mut self, delta: i32, cx: &mut Context<Self>) {
        let titles = self.game_title_map();
        let today = today_utc();
        let Some(state) = self.stats_modal.as_mut() else {
            return;
        };
        if delta > 0 && !state.period.can_step_forward(state.anchor, today) {
            return;
        }
        state.anchor = state.period.step(state.anchor, delta);
        state.stats = self.backend.period_stats(state.period, state.anchor, &titles);
        cx.notify();
    }

    fn open_year_in_review(&mut self, year: i32, cx: &mut Context<Self>) {
        let titles = self.game_title_map();
        let review = self.backend.year_in_review(year, &titles);
        let top_keys: Vec<String> = review
            .top_games
            .iter()
            .take(3)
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
            state.drag_start_x = None;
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
        let top_cover = review
            .top_game
            .as_ref()
            .and_then(|top| self.game_cover_image(&top.game_key))
            .and_then(|img| extract_rgba(&img));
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
                .spawn(async move { save_share_card(&save_path, &review, top_cover.as_ref()) })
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

    pub(crate) fn statistics_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = self.stats_modal.as_ref().map(|s| s.view) else {
            return div().into_any_element();
        };
        match view {
            StatsView::Dashboard => self.statistics_dashboard_modal(cx),
            StatsView::YearInReview { year, slide } => {
                self.year_in_review_modal(year, slide, cx)
            }
        }
    }

    fn statistics_dashboard_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        let goal_picker_open = state.goal_picker_open;
        let review_year = stats.year;

        let cover_map: HashMap<String, Arc<RenderImage>> = stats
            .top_games
            .iter()
            .take(8)
            .filter_map(|g| {
                self.game_cover_image(&g.game_key)
                    .map(|img| (g.game_key.clone(), img))
            })
            .collect();

        let year_candidates: Vec<(String, String, bool)> = if goal_picker_open {
            let year_stats = self.backend.period_stats(
                StatsPeriod::Year,
                anchor,
                &self.game_title_map(),
            );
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

        let chart = stats_activity_chart(&stats);
        let max_game_secs = stats
            .top_games
            .first()
            .map_or(1, |g| g.total_seconds.max(1));

        modal(42., |panel| {
            panel
                .track_focus(&focus)
                .max_h(relative(0.86))
                .gap(rems(0.95))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.dismiss_statistics(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.3))
                                .child("Statistics"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.5))
                                .child(
                                    text_button("open-year-in-review", "Year in review")
                                        .rounded_full()
                                        .bg(rgba(0xffffff22))
                                        .text_color(rgb(0xf0f8f3))
                                        .hover(|s| s.bg(rgba(0xffffff30)))
                                        .child(
                                            icon("star")
                                                .size(rems(1.))
                                                .text_color(rgb(0xf0f8f3)),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_year_in_review(review_year, cx);
                                        })),
                                )
                                .child(
                                    crate::header::button("close-statistics", "close", false)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_statistics(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.6))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .p(rems(0.2))
                                .rounded_full()
                                .bg(rgba(0xffffff10))
                                .children(StatsPeriod::ALL.into_iter().enumerate().map(|(idx, choice)| {
                                    let active = choice == period;
                                    div()
                                        .id(("stats-period", idx))
                                        .px(rems(0.85))
                                        .py(rems(0.35))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .text_size(rems(0.95))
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
                                            rgb(0xf0f8f3)
                                        } else {
                                            rgb(0xaabdb4)
                                        })
                                        .hover(|s| {
                                            s.bg(if active {
                                                rgba(0xffffff28)
                                            } else {
                                                rgba(0xffffff14)
                                            })
                                        })
                                        .child(choice.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_statistics_period(choice, cx);
                                        }))
                                })),
                        )
                        .when(period != StatsPeriod::AllTime, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.35))
                                    .child(
                                        div()
                                            .id("stats-period-prev")
                                            .size(rems(2.))
                                            .rounded_full()
                                            .bg(rgba(0xffffff10))
                                            .hover(|s| s.bg(rgba(0xffffff20)))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon("back").size(rems(1.)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.step_statistics_period(-1, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .px(rems(0.4))
                                            .text_size(rems(0.95))
                                            .text_color(rgb(0xdbe8e1))
                                            .child(stats.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .id("stats-period-next")
                                            .size(rems(2.))
                                            .rounded_full()
                                            .bg(rgba(0xffffff10))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(can_step_forward, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.bg(rgba(0xffffff20)))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.step_statistics_period(1, cx);
                                                    }))
                                            })
                                            .when(!can_step_forward, |d| d.opacity(0.35))
                                            .child(icon("next").size(rems(1.))),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .id("statistics-body")
                        .w_full()
                        .max_h(rems(35.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.85))
                                .child(
                                    div()
                                        .flex()
                                        .gap(rems(0.6))
                                        .child(stat_tile(
                                            "Total playtime",
                                            format_hours(stats.total_seconds),
                                            (stats.active_days > 0).then(|| {
                                                format!("{} active days", stats.active_days)
                                            }),
                                        ))
                                        .child(stat_tile(
                                            "Sessions",
                                            stats.session_count.to_string(),
                                            (stats.average_session_seconds > 0).then(|| {
                                                format!(
                                                    "avg {}",
                                                    format_duration(stats.average_session_seconds)
                                                )
                                            }),
                                        ))
                                        .child(stat_tile(
                                            "Games",
                                            stats.unique_games.to_string(),
                                            stats.longest_session.as_ref().map(|s| {
                                                format!("best {}", format_duration(s.duration_seconds))
                                            }),
                                        ))
                                        .child(stat_tile(
                                            "Streak",
                                            if stats.streaks.current_days > 0 {
                                                format!("{}d", stats.streaks.current_days)
                                            } else {
                                                "0d".into()
                                            },
                                            (stats.streaks.longest_days > 0).then(|| {
                                                format!("best {}d", stats.streaks.longest_days)
                                            }),
                                        )),
                                )
                                .child(chart)
                                .child(
                                    div()
                                        .w_full()
                                        .p(rems(0.95))
                                        .rounded(rems(0.95))
                                        .bg(rgba(0xffffff0f))
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.65))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xf0f8f3))
                                                        .child("Top games"),
                                                )
                                                .when(!stats.top_games.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .text_size(rems(0.95))
                                                            .text_color(rgb(0xb4c0ba))
                                                            .child(format!(
                                                                "{} played",
                                                                stats.unique_games
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(if stats.top_games.is_empty() {
                                            div()
                                                .py(rems(0.6))
                                                .text_size(rems(0.95))
                                                .text_color(rgb(0xaabdb4))
                                                .child("No sessions recorded in this period yet.")
                                                .into_any_element()
                                        } else {
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.55))
                                                .children(
                                                    stats.top_games.iter().take(8).enumerate().map(
                                                        |(idx, game)| {
                                                            let key = game.game_key.clone();
                                                            let ratio = (game.total_seconds as f32
                                                                / max_game_secs as f32)
                                                                .clamp(0.04, 1.);
                                                            let cover =
                                                                cover_map.get(&game.game_key).cloned();
                                                            let has_library_game = self
                                                                .games
                                                                .iter()
                                                                .any(|g| g.source.key == game.game_key);
                                                            div()
                                                                .id(("stats-top-game", idx))
                                                                .flex()
                                                                .items_center()
                                                                .gap(rems(0.65))
                                                                .p(rems(0.45))
                                                                .rounded(rems(0.75))
                                                                .when(has_library_game, |d| {
                                                                    d.cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(rgba(0xffffff12))
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.close_statistics(cx);
                                                                                this.open_details(&key, cx);
                                                                            },
                                                                        ))
                                                                })
                                                                .child(
                                                                    div()
                                                                        .w(rems(2.))
                                                                        .h(rems(2.75))
                                                                        .flex_none()
                                                                        .rounded(rems(0.35))
                                                                        .overflow_hidden()
                                                                        .bg(rgba(0xffffff14))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when_some(cover, |d, img_data| {
                                                                            d.child(
                                                                                img(img_data)
                                                                                    .size_full()
                                                                                    .object_fit(
                                                                                        ObjectFit::Cover,
                                                                                    ),
                                                                            )
                                                                        })
                                                                        .when(
                                                                            !cover_map.contains_key(
                                                                                &game.game_key,
                                                                            ),
                                                                            |d| {
                                                                                d.child(
                                                                                    div()
                                                                                        .text_size(rems(0.95))
                                                                                        .text_color(rgb(0xb4c0ba))
                                                                                        .child(format!(
                                                                                            "{}",
                                                                                            idx + 1
                                                                                        )),
                                                                                )
                                                                            },
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(rems(0.3))
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_between()
                                                                                .gap(rems(0.5))
                                                                                .child(
                                                                                    div()
                                                                                        .flex_1()
                                                                                        .min_w_0()
                                                                                        .truncate()
                                                                                        .font_weight(
                                                                                            FontWeight::MEDIUM,
                                                                                        )
                                                                                        .child(
                                                                                            game.title
                                                                                                .clone(),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .flex_none()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .gap(rems(0.45))
                                                                                        .when(
                                                                                            game.beaten,
                                                                                            |d| {
                                                                                                d.child(
                                                                                                    div()
                                                                                                        .px(rems(0.5))
                                                                                                        .py(rems(0.15))
                                                                                                        .rounded_full()
                                                                                                        .bg(rgba(0xffffff22))
                                                                                                        .text_size(rems(0.95))
                                                                                                        .text_color(rgb(0xf0f8f3))
                                                                                                        .child("Beaten"),
                                                                                                )
                                                                                            },
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .font_weight(
                                                                                                    FontWeight::SEMIBOLD,
                                                                                                )
                                                                                                .text_color(rgb(0xf0f8f3))
                                                                                                .child(format_duration(
                                                                                                    game.total_seconds,
                                                                                                )),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .w_full()
                                                                                .h(rems(0.35))
                                                                                .rounded_full()
                                                                                .overflow_hidden()
                                                                                .bg(rgba(0xffffff14))
                                                                                .child(
                                                                                    div()
                                                                                        .h_full()
                                                                                        .rounded_full()
                                                                                        .w(relative(ratio))
                                                                                        .bg(if idx == 0 {
                                                                                            rgb(0xf0f8f3)
                                                                                        } else {
                                                                                            rgb(0xb4c0ba)
                                                                                        }),
                                                                                ),
                                                                        ),
                                                                )
                                                        },
                                                    ),
                                                )
                                                .into_any_element()
                                        }),
                                )
                                .child(self.yearly_goal_card(
                                    review_year,
                                    stats.yearly_goal.as_ref(),
                                    goal_picker_open,
                                    year_candidates,
                                    cx,
                                ))
                                .when(
                                    !stats.milestones.is_empty()
                                        || stats.peak_weekday.is_some()
                                        || stats.time_of_day_label.is_some(),
                                    |d| {
                                        d.child(milestones_and_habits_card(&stats))
                                    },
                                ),
                        ),
                )
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_statistics(cx);
                cx.stop_propagation();
            }),
        )
        .into_any_element()
    }

    fn yearly_goal_card(
        &self,
        year: i32,
        goal: Option<&raesir_backend::game_sessions::GoalProgress>,
        picker_open: bool,
        candidates: Vec<(String, String, bool)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let target = goal.map(|g| g.target).unwrap_or(0);
        let beaten_count = goal.map(|g| g.beaten_count).unwrap_or(0);
        let percent = goal.map(|g| g.percent).unwrap_or(0.);

        div()
            .w_full()
            .p(rems(0.95))
            .rounded(rems(0.95))
            .bg(rgba(0xffffff0f))
            .flex()
            .flex_col()
            .gap(rems(0.6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f8f3))
                                    .child(format!("{year} beaten goal")),
                            )
                            .when(target > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(rems(0.95))
                                        .text_color(rgb(0xdce6e1))
                                        .child(format!(
                                            "{beaten_count} / {target} ({:.0}%)",
                                            percent * 100.
                                        )),
                                )
                            }),
                    )
                    .child(if target == 0 {
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.35))
                            .children([6u32, 12, 24].into_iter().map(|preset| {
                                div()
                                    .id(("goal-preset", preset as usize))
                                    .px(rems(0.75))
                                    .py(rems(0.3))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff26)))
                                    .cursor_pointer()
                                    .text_size(rems(0.95))
                                    .child(format!("{preset} games"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_yearly_goal_target(year, Some(preset), cx);
                                    }))
                            }))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.35))
                            .child(
                                div()
                                    .id("goal-target-dec")
                                    .px(rems(0.65))
                                    .py(rems(0.25))
                                    .rounded(rems(0.5))
                                    .bg(rgba(0xffffff12))
                                    .hover(|s| s.bg(rgba(0xffffff22)))
                                    .cursor_pointer()
                                    .child("-")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = target.saturating_sub(1);
                                        this.update_yearly_goal_target(
                                            year,
                                            (next > 0).then_some(next),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .id("goal-target-inc")
                                    .px(rems(0.65))
                                    .py(rems(0.25))
                                    .rounded(rems(0.5))
                                    .bg(rgba(0xffffff12))
                                    .hover(|s| s.bg(rgba(0xffffff22)))
                                    .cursor_pointer()
                                    .child("+")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_yearly_goal_target(
                                            year,
                                            Some(target.saturating_add(1)),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .id("goal-toggle-picker")
                                    .px(rems(0.75))
                                    .py(rems(0.25))
                                    .rounded(rems(0.5))
                                    .bg(rgba(0xffffff12))
                                    .hover(|s| s.bg(rgba(0xffffff22)))
                                    .cursor_pointer()
                                    .text_size(rems(0.95))
                                    .child(if picker_open { "Done" } else { "Mark beaten" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(state) = this.stats_modal.as_mut() {
                                            state.goal_picker_open = !state.goal_picker_open;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("goal-clear")
                                    .px(rems(0.65))
                                    .py(rems(0.25))
                                    .rounded(rems(0.5))
                                    .bg(rgba(0xffffff12))
                                    .hover(|s| s.bg(rgba(0xff8f8f26)))
                                    .cursor_pointer()
                                    .text_size(rems(0.95))
                                    .text_color(rgb(0xb4c0ba))
                                    .child("Clear")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(state) = this.stats_modal.as_mut() {
                                            state.goal_picker_open = false;
                                        }
                                        this.update_yearly_goal_target(year, None, cx);
                                    })),
                            )
                            .into_any_element()
                    }),
            )
            .when(target == 0, |d| {
                d.child(
                    div()
                        .text_size(rems(0.95))
                        .text_color(rgb(0xb4c0ba))
                        .child("Optional: track how many games you beat this year."),
                )
            })
            .when(target > 0, |d| {
                d.child(
                    div()
                        .w_full()
                        .h(rems(0.4))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(0xffffff18))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(percent))
                                .bg(rgb(0xf0f8f3)),
                        ),
                )
            })
            .when(picker_open && !candidates.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.35))
                        .pt(rems(0.25))
                        .children(candidates.into_iter().enumerate().map(
                            |(idx, (key, title, beaten))| {
                                div()
                                    .id(("goal-pick-game", idx))
                                    .px(rems(0.75))
                                    .py(rems(0.35))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_size(rems(0.95))
                                    .bg(if beaten {
                                        rgba(0xffffff28)
                                    } else {
                                        rgba(0xffffff12)
                                    })
                                    .text_color(if beaten {
                                        rgb(0xf0f8f3)
                                    } else {
                                        rgb(0xc8d2cd)
                                    })
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .child(title)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_statistics_beaten(year, key.clone(), cx);
                                    }))
                            },
                        )),
                )
            })
    }

    fn year_in_review_modal(
        &mut self,
        year: i32,
        slide: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.stats_modal.as_ref() else {
            return div().into_any_element();
        };
        let review = state
            .review
            .clone()
            .unwrap_or_else(|| self.backend.year_in_review(year, &self.game_title_map()));
        let available_years = state.available_years.clone();
        let focus = state.focus.clone();
        let exporting = state.exporting;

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
        let top_game_cover = review
            .top_game
            .as_ref()
            .and_then(|g| self.game_cover_image(&g.game_key));
        let top_covers: HashMap<String, Arc<RenderImage>> = review
            .top_games
            .iter()
            .filter_map(|g| {
                self.game_cover_image(&g.game_key)
                    .map(|img| (g.game_key.clone(), img))
            })
            .collect();

        let card_body = match slide {
            0 => review_slide_overview(&review),
            1 => review_slide_top_game(&review, top_game_cover),
            2 => review_slide_top_five(&review, &top_covers),
            3 => review_slide_rhythm(&review),
            _ => review_slide_summary(&review, exporting, cx),
        };

        modal(42., |panel| {
            panel
                .track_focus(&focus)
                .p_0()
                .gap_0()
                .overflow_hidden()
                .bg(rgba(0x101412f2))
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
                        "right" | "space" => {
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
                .child(
                    div()
                        .id("review-card-stage")
                        .relative()
                        .w_full()
                        .h(rems(36.))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, _| {
                                if let Some(state) = this.stats_modal.as_mut() {
                                    state.drag_start_x = Some(f32::from(event.position.x));
                                }
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseUpEvent, _, cx| {
                                if let Some(state) = this.stats_modal.as_mut()
                                    && let Some(start_x) = state.drag_start_x.take()
                                {
                                    let dx = f32::from(event.position.x) - start_x;
                                    if dx < -44. && state.step_review_slide(1) {
                                        cx.notify();
                                    } else if dx > 44. && state.step_review_slide(-1) {
                                        cx.notify();
                                    }
                                }
                            }),
                        )
                        .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                            let delta = event.delta.pixel_delta(window.rem_size() * 2.5);
                            if delta.x.abs() > px(24.) && delta.x.abs() > delta.y.abs() {
                                let step = if delta.x < px(0.) { 1 } else { -1 };
                                if this
                                    .stats_modal
                                    .as_mut()
                                    .is_some_and(|s| s.step_review_slide(step))
                                {
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            }
                        }))
                        .when_some(blurred_backdrop, |d, blur| {
                            d.child(
                                img(blur)
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .object_fit(ObjectFit::Cover),
                            )
                        })
                        .child(
                            div().absolute().inset_0().bg(linear_gradient(
                                180.,
                                linear_color_stop(rgba(0x0b120ec4), 0.),
                                linear_color_stop(rgba(0x080c0ae8), 1.),
                            )),
                        )
                        .child(
                            div()
                                .relative()
                                .size_full()
                                .p(rems(1.5))
                                .flex()
                                .flex_col()
                                .justify_between()
                                .gap(rems(1.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.85))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .gap(rems(0.35))
                                                .children((0..REVIEW_SLIDES).map(|idx| {
                                                    div()
                                                        .id(("review-dot", idx))
                                                        .flex_1()
                                                        .h(rems(0.28))
                                                        .rounded_full()
                                                        .cursor_pointer()
                                                        .bg(if idx == slide {
                                                            rgba(0xf0f8f3ff)
                                                        } else if idx < slide {
                                                            rgba(0xf0f8f388)
                                                        } else {
                                                            rgba(0xffffff33)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if this
                                                                    .stats_modal
                                                                    .as_mut()
                                                                    .is_some_and(|s| {
                                                                        s.jump_review_slide(idx)
                                                                    })
                                                                {
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(rems(0.5))
                                                .child(
                                                    text_button("review-back", "Stats")
                                                        .rounded_full()
                                                        .bg(rgba(0xffffff16))
                                                        .child(icon("back").size(rems(0.95)))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(state) =
                                                                this.stats_modal.as_mut()
                                                            {
                                                                state.view = StatsView::Dashboard;
                                                            }
                                                            cx.notify();
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(rems(0.35))
                                                        .when(available_years.len() > 1, |d| {
                                                            d.children(
                                                                available_years.iter().take(4).map(
                                                                    |&yr| {
                                                                        let selected = yr == year;
                                                                        div()
                                                                            .id((
                                                                                "review-year",
                                                                                yr as usize,
                                                                            ))
                                                                            .px(rems(0.75))
                                                                            .py(rems(0.3))
                                                                            .rounded_full()
                                                                            .cursor_pointer()
                                                                            .text_size(rems(0.95))
                                                                            .bg(if selected {
                                                                                rgba(0xffffff28)
                                                                            } else {
                                                                                rgba(0xffffff14)
                                                                            })
                                                                            .text_color(if selected {
                                                                                rgb(0xf0f8f3)
                                                                            } else {
                                                                                rgb(0xc8d2cd)
                                                                            })
                                                                            .child(yr.to_string())
                                                                            .on_click(cx.listener(
                                                                                move |this, _, _, cx| {
                                                                                    this.open_year_in_review(yr, cx);
                                                                                },
                                                                            ))
                                                                    },
                                                                ),
                                                            )
                                                        })
                                                        .child(
                                                            crate::header::button(
                                                                "close-review",
                                                                "close",
                                                                false,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.close_statistics(cx);
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        ),
                                )
                                .child(div().flex_1().min_h_0().flex().items_center().child(card_body))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            text_button("review-prev", "Previous")
                                                .rounded_full()
                                                .bg(rgba(0xffffff14))
                                                .when(slide == 0, |d| d.opacity(0.35).cursor_default())
                                                .when(slide > 0, |d| {
                                                    d.on_click(cx.listener(|this, _, _, cx| {
                                                        if this
                                                            .stats_modal
                                                            .as_mut()
                                                            .is_some_and(|s| s.step_review_slide(-1))
                                                        {
                                                            cx.notify();
                                                        }
                                                    }))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(rems(0.95))
                                                .text_color(rgb(0xb4c0ba))
                                                .child(format!(
                                                    "{} / {} · Drag or use ← →",
                                                    slide + 1,
                                                    REVIEW_SLIDES
                                                )),
                                        )
                                        .child(
                                            text_button(
                                                "review-next",
                                                if slide + 1 == REVIEW_SLIDES {
                                                    "Done"
                                                } else {
                                                    "Next"
                                                },
                                            )
                                            .rounded_full()
                                            .bg(rgba(0xffffff24))
                                            .text_color(rgb(0xf0f8f3))
                                            .hover(|s| s.bg(rgba(0xffffff34)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if slide + 1 == REVIEW_SLIDES {
                                                    if let Some(state) = this.stats_modal.as_mut() {
                                                        state.view = StatsView::Dashboard;
                                                    }
                                                    cx.notify();
                                                } else if this
                                                    .stats_modal
                                                    .as_mut()
                                                    .is_some_and(|s| s.step_review_slide(1))
                                                {
                                                    cx.notify();
                                                }
                                            })),
                                        ),
                                ),
                        ),
                )
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_statistics(cx);
                cx.stop_propagation();
            }),
        )
        .into_any_element()
    }
}

fn stat_tile(label: &'static str, value: String, sub: Option<String>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .p(rems(0.85))
        .rounded(rems(0.9))
        .bg(rgba(0xffffff0f))
        .flex()
        .flex_col()
        .gap(rems(0.2))
        .child(
            div()
                .text_size(rems(0.95))
                .text_color(rgb(0xb4c0ba))
                .child(label),
        )
        .child(
            div()
                .text_size(rems(1.35))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xf0f8f3))
                .child(value),
        )
        .when_some(sub, |d, text| {
            d.child(
                div()
                    .text_size(rems(0.95))
                    .text_color(rgb(0x98a8a0))
                    .child(text),
            )
        })
}

fn stats_activity_chart(stats: &PeriodStats) -> Div {
    let max_secs = stats
        .buckets
        .iter()
        .map(|b| b.seconds)
        .max()
        .unwrap_or(0);
    let dense = stats.buckets.len() > 14;

    div()
        .w_full()
        .p(rems(0.95))
        .rounded(rems(0.95))
        .bg(rgba(0xffffff0f))
        .flex()
        .flex_col()
        .gap(rems(0.55))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xf0f8f3))
                        .child("Activity"),
                )
                .when_some(stats.peak_bucket_label.clone(), |d, peak| {
                    d.child(
                        div()
                            .text_size(rems(0.95))
                            .text_color(rgb(0xb4c0ba))
                            .child(format!("Peak {peak}")),
                    )
                }),
        )
        .child(
            div()
                .w_full()
                .h(rems(6.))
                .flex()
                .items_end()
                .gap(rems(if dense { 0.15 } else { 0.35 }))
                .children(stats.buckets.iter().enumerate().map(|(idx, bucket)| {
                    let ratio = if max_secs > 0 {
                        bucket.seconds as f32 / max_secs as f32
                    } else {
                        0.
                    };
                    let tip = if bucket.seconds > 0 {
                        format!(
                            "{} · {} ({} {})",
                            bucket.detail_label,
                            format_duration(bucket.seconds),
                            bucket.sessions,
                            if bucket.sessions == 1 {
                                "session"
                            } else {
                                "sessions"
                            }
                        )
                    } else {
                        format!("{} · No play", bucket.detail_label)
                    };
                    div()
                        .id(("stats-bucket-bar", idx))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_end()
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .child(
                            div()
                                .w_full()
                                .rounded(rems(if dense { 0.15 } else { 0.25 }))
                                .bg(if bucket.seconds == 0 {
                                    rgba(0xffffff16)
                                } else if bucket.is_current {
                                    rgba(0xf0f8f3ff)
                                } else {
                                    rgba(0xdce6e1b8)
                                })
                                .when(bucket.seconds == 0, |d| d.h(px(3.)))
                                .when(bucket.seconds > 0, |d| d.h(relative(ratio.max(0.1)))),
                        )
                })),
        )
        .child(
            div()
                .w_full()
                .flex()
                .gap(rems(if dense { 0.15 } else { 0.35 }))
                .children(stats.buckets.iter().map(|bucket| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_center()
                        .text_size(rems(0.95))
                        .text_color(if bucket.is_current {
                            rgb(0xf0f8f3)
                        } else {
                            rgb(0x98a8a0)
                        })
                        .child(bucket.label.clone())
                })),
        )
}

fn milestones_and_habits_card(stats: &PeriodStats) -> Div {
    let habit_line = match (&stats.peak_weekday, &stats.time_of_day_label) {
        (Some((day, _)), Some(persona)) => Some(format!("Most active on {day}s · {persona}")),
        (Some((day, _)), None) => Some(format!("Most active on {day}s")),
        (None, Some(persona)) => Some(persona.clone()),
        (None, None) => None,
    };

    div()
        .w_full()
        .p(rems(0.95))
        .rounded(rems(0.95))
        .bg(rgba(0xffffff0f))
        .flex()
        .flex_col()
        .gap(rems(0.55))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.5))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xf0f8f3))
                        .child("Milestones"),
                )
                .when_some(habit_line, |d, text| {
                    d.child(
                        div()
                            .text_size(rems(0.95))
                            .text_color(rgb(0xb4c0ba))
                            .child(text),
                    )
                }),
        )
        .when(!stats.milestones.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.4))
                    .children(stats.milestones.iter().map(|m| {
                        div()
                            .px(rems(0.75))
                            .py(rems(0.3))
                            .rounded_full()
                            .bg(rgba(0xffffff18))
                            .text_size(rems(0.95))
                            .text_color(rgb(0xe8f0ec))
                            .child(m.label.clone())
                    })),
            )
        })
}

fn review_eyebrow(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(rems(0.95))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xb4c0ba))
        .child(text.into())
}

fn review_slide_overview(review: &YearInReview) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(1.))
        .child(review_eyebrow(format!("{} IN REVIEW", review.year)))
        .child(
            div()
                .text_size(rems(3.4))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(0xf0f8f3))
                .child(format_hours(review.total_seconds)),
        )
        .child(
            div()
                .text_size(rems(1.1))
                .text_color(rgb(0xdbe8e1))
                .whitespace_normal()
                .child(if review.total_seconds == 0 {
                    format!(
                        "No play history found for {} yet.",
                        review.year
                    )
                } else if review.session_count == 0 {
                    format!(
                        "Across {} games played in {} (imported from store history).",
                        review.unique_games, review.year
                    )
                } else {
                    format!(
                        "{} sessions across {} games over {} active days.",
                        review.session_count, review.unique_games, review.active_days
                    )
                }),
        )
        .child(
            div()
                .flex()
                .gap(rems(0.65))
                .pt(rems(0.5))
                .child(review_metric_pill(
                    "Longest streak",
                    format!("{} days", review.longest_streak_days),
                ))
                .child(review_metric_pill(
                    "Style",
                    review.time_of_day_label.clone(),
                ))
                .when_some(review.peak_month.as_ref(), |d, (month, _)| {
                    d.child(review_metric_pill("Peak month", month.clone()))
                }),
        )
}

fn review_slide_top_game(
    review: &YearInReview,
    cover: Option<Arc<RenderImage>>,
) -> Div {
    let Some(top) = &review.top_game else {
        return div()
            .w_full()
            .flex()
            .flex_col()
            .gap(rems(0.75))
            .child(review_eyebrow("MOST PLAYED"))
            .child(
                div()
                    .text_size(rems(1.8))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Your #1 game awaits"),
            )
            .child(
                div()
                    .text_color(rgb(0xaabdb4))
                    .child("Launch a game through Raesir to crown your game of the year."),
            );
    };
    let share_pct = (top.share * 100.).round() as u32;
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(rems(1.5))
        .when_some(cover, |d, img_data| {
            d.child(
                div()
                    .w(rems(10.5))
                    .h(rems(15.5))
                    .flex_none()
                    .rounded(rems(0.95))
                    .overflow_hidden()
                    .shadow_lg()
                    .border_1()
                    .border_color(rgba(0xffffff28))
                    .child(img(img_data).size_full().object_fit(ObjectFit::Cover)),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(rems(0.65))
                .child(review_eyebrow(format!("#1 GAME OF {}", review.year)))
                .child(
                    div()
                        .text_size(rems(2.))
                        .font_weight(FontWeight::BOLD)
                        .whitespace_normal()
                        .child(top.title.clone()),
                )
                .child(
                    div()
                        .text_size(rems(1.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xe8f0ec))
                        .child(format_hours(top.total_seconds)),
                )
                .child(
                    div()
                        .text_size(rems(1.))
                        .text_color(rgb(0xdbe8e1))
                        .whitespace_normal()
                        .child(if top.session_count > 0 {
                            format!(
                                "{share_pct}% of your total playtime across {} sessions.",
                                top.session_count
                            )
                        } else {
                            format!("{share_pct}% of your total playtime.")
                        }),
                )
                .when_some(review.longest_session.as_ref(), |d, longest| {
                    d.child(
                        div()
                            .text_size(rems(0.95))
                            .text_color(rgb(0xb4c0ba))
                            .child(format!(
                                "Longest single session: {} ({})",
                                format_duration(longest.duration_seconds),
                                longest.title
                            )),
                    )
                }),
        )
}

fn review_slide_top_five(
    review: &YearInReview,
    covers: &HashMap<String, Arc<RenderImage>>,
) -> Div {
    let max_secs = review
        .top_games
        .first()
        .map_or(1, |g| g.total_seconds.max(1));
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(0.85))
        .child(review_eyebrow(format!("TOP GAMES OF {}", review.year)))
        .child(if review.top_games.is_empty() {
            div()
                .text_color(rgb(0xaabdb4))
                .child("No games played yet this year.")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(rems(0.65))
                .children(review.top_games.iter().take(5).enumerate().map(|(idx, game)| {
                    let ratio = (game.total_seconds as f32 / max_secs as f32).clamp(0.06, 1.);
                    let cover = covers.get(&game.game_key).cloned();
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .w(rems(1.6))
                                .font_weight(FontWeight::BOLD)
                                .text_color(if idx == 0 {
                                    rgb(0xf0f8f3)
                                } else {
                                    rgb(0xb4c0ba)
                                })
                                .child(format!("#{}", idx + 1)),
                        )
                        .when_some(cover, |d, img_data| {
                            d.child(
                                div()
                                    .w(rems(1.9))
                                    .h(rems(2.6))
                                    .flex_none()
                                    .rounded(rems(0.35))
                                    .overflow_hidden()
                                    .child(img(img_data).size_full().object_fit(ObjectFit::Cover)),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(rems(0.28))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.5))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(game.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xf0f8f3))
                                                .child(format_duration(game.total_seconds)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(rems(0.35))
                                        .rounded_full()
                                        .bg(rgba(0xffffff1a))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .rounded_full()
                                                .w(relative(ratio))
                                                .bg(if idx == 0 {
                                                    rgb(0xf0f8f3)
                                                } else {
                                                    rgb(0xb4c0ba)
                                                }),
                                        ),
                                ),
                        )
                }))
                .into_any_element()
        })
}

fn review_slide_rhythm(review: &YearInReview) -> Div {
    let max_secs = review
        .monthly_buckets
        .iter()
        .map(|b| b.seconds)
        .max()
        .unwrap_or(0);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(1.))
        .child(review_eyebrow("YOUR RHYTHM"))
        .child(
            div()
                .text_size(rems(1.75))
                .font_weight(FontWeight::BOLD)
                .child(review.time_of_day_label.clone()),
        )
        .child(
            div()
                .w_full()
                .p(rems(0.9))
                .rounded(rems(0.95))
                .bg(rgba(0xffffff12))
                .flex()
                .flex_col()
                .gap(rems(0.45))
                .child(
                    div()
                        .w_full()
                        .h(rems(7.5))
                        .flex()
                        .items_end()
                        .gap(rems(0.35))
                        .children(review.monthly_buckets.iter().map(|bucket| {
                            let ratio = if max_secs > 0 {
                                bucket.seconds as f32 / max_secs as f32
                            } else {
                                0.
                            };
                            div()
                                .flex_1()
                                .h_full()
                                .flex()
                                .items_end()
                                .child(
                                    div()
                                        .w_full()
                                        .rounded(rems(0.25))
                                        .bg(if bucket.seconds == 0 {
                                            rgba(0xffffff18)
                                        } else if bucket.seconds == max_secs {
                                            rgba(0xf0f8f3ff)
                                        } else {
                                            rgba(0xdce6e1aa)
                                        })
                                        .when(bucket.seconds == 0, |d| d.h(px(3.)))
                                        .when(bucket.seconds > 0, |d| {
                                            d.h(relative(ratio.max(0.1)))
                                        }),
                                )
                        })),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .gap(rems(0.35))
                        .children(review.monthly_buckets.iter().map(|b| {
                            div()
                                .flex_1()
                                .text_center()
                                .text_size(rems(0.95))
                                .text_color(rgb(0xb4c0ba))
                                .child(b.label.clone())
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .gap(rems(0.65))
                .when_some(review.peak_month.as_ref(), |d, (month, secs)| {
                    d.child(review_metric_pill(
                        "Peak month",
                        format!("{month} · {}", format_duration(*secs)),
                    ))
                })
                .when_some(review.peak_weekday.as_ref(), |d, (day, _)| {
                    d.child(review_metric_pill("Favorite day", day.clone()))
                })
                .child(review_metric_pill(
                    "Longest streak",
                    format!("{} days", review.longest_streak_days),
                )),
        )
}

fn review_slide_summary(
    review: &YearInReview,
    exporting: bool,
    cx: &mut Context<Launcher>,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(0.9))
        .child(review_eyebrow(format!("{} SNAPSHOT", review.year)))
        .child(
            div()
                .flex()
                .gap(rems(0.65))
                .child(review_metric_pill("Playtime", format_hours(review.total_seconds)))
                .child(review_metric_pill("Games", review.unique_games.to_string()))
                .child(review_metric_pill("Sessions", review.session_count.to_string()))
                .child(review_metric_pill(
                    "Streak",
                    format!("{}d", review.longest_streak_days),
                )),
        )
        .when(!review.top_games.is_empty(), |d| {
            d.child(
                div()
                    .p(rems(0.85))
                    .rounded(rems(0.9))
                    .bg(rgba(0xffffff12))
                    .flex()
                    .flex_col()
                    .gap(rems(0.4))
                    .children(review.top_games.iter().take(3).enumerate().map(|(i, g)| {
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{}. {}", i + 1, g.title)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f8f3))
                                    .child(format_duration(g.total_seconds)),
                            )
                    })),
            )
        })
        .when_some(review.goal_target, |d, target| {
            let pct = (review.beaten_count as f32 / target.max(1) as f32).clamp(0., 1.);
            d.child(
                div()
                    .p(rems(0.8))
                    .rounded(rems(0.9))
                    .bg(rgba(0xffffff12))
                    .flex()
                    .flex_col()
                    .gap(rems(0.35))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(format!("{} beaten goal", review.year))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f8f3))
                                    .child(format!("{} / {}", review.beaten_count, target)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(rems(0.35))
                            .rounded_full()
                            .bg(rgba(0xffffff1a))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(relative(pct))
                                    .bg(rgb(0xf0f8f3)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pt(rems(0.25))
                .child(
                    div()
                        .text_size(rems(0.95))
                        .text_color(rgb(0xb4c0ba))
                        .child("Save a 1200×675 translucent share card"),
                )
                .child(
                    text_button(
                        "export-review-png",
                        if exporting {
                            "Exporting…"
                        } else {
                            "Export share card PNG"
                        },
                    )
                    .rounded_full()
                    .bg(rgba(0xffffff24))
                    .text_color(rgb(0xf0f8f3))
                    .hover(|s| s.bg(rgba(0xffffff34)))
                    .when(!exporting, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.export_year_in_review_png(cx);
                        }))
                    }),
                ),
        )
}

fn review_metric_pill(label: &'static str, value: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .px(rems(0.8))
        .py(rems(0.6))
        .rounded(rems(0.85))
        .bg(rgba(0xffffff14))
        .flex()
        .flex_col()
        .gap(rems(0.15))
        .child(
            div()
                .text_size(rems(0.95))
                .text_color(rgb(0xb4c0ba))
                .child(label),
        )
        .child(
            div()
                .text_size(rems(1.1))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xf0f8f3))
                .truncate()
                .child(value),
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
            let StatsView::YearInReview { slide, .. } = view else {
                return false;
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
    }
}
