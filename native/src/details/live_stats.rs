use super::{extras::compact_count, icon, muted, spinner, DetailsPage, Tooltip};
use gpui::{prelude::*, *};
use raesir_backend::{
    details::live_stats::{ChartRange, CommunityPlaytime, GameLiveStats, ReviewMomentum, SteamRank},
    game_sessions::format_hours,
};

pub(super) struct LiveStatsState {
    pub open: bool,
    pub focus: FocusHandle,
    pub range: ChartRange,
    pub data: Option<GameLiveStats>,
    pub loading: bool,
    pub error: Option<String>,
    pub task: Option<Task<()>>,
}

impl LiveStatsState {
    pub fn new(cx: &mut Context<DetailsPage>) -> Self {
        Self {
            open: false,
            focus: cx.focus_handle(),
            range: ChartRange::Days7,
            data: None,
            loading: false,
            error: None,
            task: None,
        }
    }
}

impl DetailsPage {
    pub(super) fn resolved_steam_appid(&self) -> Option<String> {
        raesir_backend::details::live_stats::resolve_steam_appid(&self.game, self.data.as_deref())
    }

    pub(super) fn open_online_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(appid) = self.resolved_steam_appid() else {
            return;
        };
        self.extras.specs_open = false;
        self.extras.active_capture = None;
        self.live_stats.open = true;
        self.live_stats.error = None;
        if self
            .live_stats
            .data
            .as_ref()
            .is_none_or(|d| d.appid != appid)
        {
            self.live_stats.data = self.backend.cached_live_stats(&appid);
        }
        window.focus(&self.live_stats.focus, cx);
        let stale = self.live_stats.data.as_ref().is_none_or(|d| {
            raesir_backend::util::unix_now().saturating_sub(d.fetched_at) >= 300
        });
        if stale {
            self.load_online_stats(appid, false, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn close_online_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.live_stats.open = false;
        self.live_stats.task = None;
        self.live_stats.loading = false;
        window.focus(&self.return_focus, cx);
        cx.notify();
    }

    fn load_online_stats(&mut self, appid: String, force: bool, cx: &mut Context<Self>) {
        self.live_stats.loading = true;
        self.live_stats.error = None;
        let backend = self.backend.clone();
        let target = appid.clone();
        self.live_stats.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.live_stats(&appid, force) })
                .await;
            this.update(cx, |this, cx| {
                this.live_stats.loading = false;
                this.live_stats.task = None;
                match result {
                    Ok(stats) => {
                        if stats.appid == target {
                            if let Some(count) = stats.current_players
                                && let Some(details) = this.data.as_mut()
                            {
                                let mut updated = (**details).clone();
                                updated.current_players = Some(count);
                                *details = std::sync::Arc::new(updated);
                            }
                            this.live_stats.data = Some(stats);
                            this.live_stats.error = None;
                        }
                    }
                    Err(err) => {
                        if this.live_stats.data.is_none() {
                            this.live_stats.error = Some(err);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn online_stats_popup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.live_stats.open {
            return div().into_any_element();
        }
        let appid = self.resolved_steam_appid().unwrap_or_default();
        let stats = self.live_stats.data.clone();
        let initial_loading = self.live_stats.loading && stats.is_none();
        let fallback_live = self.data.as_ref().and_then(|d| d.current_players);
        let live_now = stats
            .as_ref()
            .and_then(|s| s.current_players)
            .or(fallback_live);
        let user_playtime_seconds = self.effective_playtime_seconds();

        let steam_rank = stats.as_ref().and_then(|s| s.steam_rank.as_ref());
        let deck_rank = stats.as_ref().and_then(|s| s.deck_rank.as_ref());
        let loading = self.live_stats.loading;

        let refresh_appid = appid.clone();
        let refresh_control = if loading {
            div()
                .size(rems(2.6))
                .flex()
                .items_center()
                .justify_center()
                .child(spinner("online-stats-refresh-spin", 1.15))
                .into_any_element()
        } else {
            crate::header::button("refresh-online-stats", "sync", false)
                .tooltip(|_, cx| cx.new(|_| Tooltip("Refresh".into())).into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !refresh_appid.is_empty() {
                        this.load_online_stats(refresh_appid.clone(), true, cx);
                    }
                }))
                .into_any_element()
        };

        let header_links = (!appid.is_empty()).then(|| {
            let steamdb = format!("https://steamdb.info/app/{appid}/charts/");
            let steamcharts = format!("https://steamcharts.com/app/{appid}");
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .child(external_link_pill("online-link-steamdb", "SteamDB", steamdb))
                .child(external_link_pill(
                    "online-link-steamcharts",
                    "SteamCharts",
                    steamcharts,
                ))
        });

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(1.))
            .flex_none()
            .child(div().flex().items_center().children(header_links))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .flex_none()
                    .when_some(steam_rank, |d, rank| d.child(steam_rank_pill(rank)))
                    .when_some(deck_rank, |d, rank| {
                        let tip = match rank.last_period_rank {
                            Some(prev) if prev != rank.rank => {
                                format!("Steam Deck #{} (prev #{prev})", rank.rank)
                            }
                            _ => format!("Steam Deck #{}", rank.rank),
                        };
                        d.child(
                            div()
                                .id("online-deck-rank")
                                .px(rems(0.75))
                                .py(rems(0.35))
                                .rounded_full()
                                .bg(rgba(0xffffff14))
                                .text_color(rgb(0xf0f8f3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("#{} Deck", rank.rank))
                                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into()),
                        )
                    })
                    .child(refresh_control)
                    .child(
                        crate::header::button("close-online-stats", "close", false).on_click(
                            cx.listener(|this, _, window, cx| this.close_online_stats(window, cx)),
                        ),
                    ),
            );

        let peak_24h = stats.as_ref().and_then(|s| s.peak_24h);
        let now_tip = match (live_now, peak_24h) {
            (Some(now), Some(peak)) if peak > 0 => {
                let pct = ((now as f64 / peak as f64) * 100.0).round() as u64;
                Some(format!("{} playing · {pct}% of 24h peak", format_commas(now)))
            }
            (Some(now), _) => Some(format!("{} currently in game on Steam", format_commas(now))),
            _ => None,
        };
        let all_peak = stats.as_ref().and_then(|s| s.all_time_peak);
        let all_peak_label = stats
            .as_ref()
            .and_then(|s| s.all_time_peak_label.clone());
        let avg_7d = stats.as_ref().and_then(|s| s.avg_7d);
        let trend_7d = stats.as_ref().and_then(|s| s.trend_7d_pct);
        let (trend_text, trend_color) = match trend_7d {
            Some(pct) => {
                let (sign, color) = if pct >= 0.05 {
                    ("+", rgb(0x65d69a))
                } else if pct <= -0.05 {
                    ("", rgb(0xf4787b))
                } else {
                    ("", rgb(0x98a8a0))
                };
                (Some(format!("{sign}{pct:.1}%")), color)
            }
            None => (None, rgb(0x98a8a0)),
        };

        let metrics = div()
            .flex()
            .gap(rems(0.7))
            .flex_none()
            .child(metric_tile(
                "online-kpi-now",
                "Now",
                live_now.map(format_commas),
                None,
                rgb(0x98a8a0),
                initial_loading && live_now.is_none(),
                now_tip,
            ))
            .child(metric_tile(
                "online-kpi-24h",
                "24h",
                peak_24h.map(compact_count),
                None,
                rgb(0x98a8a0),
                initial_loading,
                peak_24h.map(|v| format!("{} · 24h peak", format_commas(v))),
            ))
            .child(metric_tile(
                "online-kpi-peak",
                "Peak",
                all_peak.map(compact_count),
                all_peak_label.clone(),
                rgb(0x98a8a0),
                initial_loading,
                all_peak.map(|v| match &all_peak_label {
                    Some(lbl) => format!("{} · {lbl}", format_commas(v)),
                    None => format_commas(v),
                }),
            ))
            .child(metric_tile(
                "online-kpi-7d",
                "7d avg",
                avg_7d.map(compact_count),
                trend_text,
                trend_color,
                initial_loading,
                avg_7d.map(|v| match trend_7d {
                    Some(pct) => format!("{} avg · {pct:+.1}% vs prior 7d", format_commas(v)),
                    None => format!("{} 7-day average", format_commas(v)),
                }),
            ));

        let chart_section = self.online_history_card(stats.as_ref(), initial_loading, cx);

        let reviews = stats.as_ref().and_then(|s| s.reviews.as_ref());
        let playtime = stats.as_ref().and_then(|s| s.playtime.as_ref());
        let insights = if initial_loading {
            Some(
                div()
                    .flex()
                    .gap(rems(0.8))
                    .flex_none()
                    .child(reviews_skeleton_card())
                    .child(playtime_skeleton_card()),
            )
        } else if reviews.is_some() || playtime.is_some() {
            Some(
                div()
                    .flex()
                    .gap(rems(0.8))
                    .flex_none()
                    .when_some(reviews, |d, rev| d.child(review_momentum_card(rev)))
                    .when_some(playtime, |d, pt| {
                        d.child(community_playtime_card(pt, user_playtime_seconds))
                    }),
            )
        } else {
            None
        };

        crate::views::modal(60., |dialog| {
            dialog
                .track_focus(&self.live_stats.focus)
                .max_w(relative(0.92))
                .max_h(relative(0.88))
                .gap(rems(1.05))
                .shadow_lg()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &crate::ClearSearch, window, cx| {
                    this.close_online_stats(window, cx);
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        this.close_online_stats(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(header)
                .child(metrics)
                .when_some(self.live_stats.error.clone(), |d, err| {
                    d.child(
                        div()
                            .p(rems(1.))
                            .rounded(rems(0.95))
                            .bg(rgba(0xffffff0f))
                            .child(muted(err)),
                    )
                })
                .when_some(chart_section, |d, chart| d.child(chart))
                .when_some(insights, |d, row| d.child(row))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_online_stats(window, cx);
                cx.stop_propagation();
            }),
        )
        .into_any_element()
    }

    fn effective_playtime_seconds(&self) -> u64 {
        let store_seconds = self.stats.as_ref().and_then(|s| s.playtime_seconds).unwrap_or(0);
        let local_seconds = self
            .playtime_history
            .as_ref()
            .map(|h| h.total_seconds)
            .unwrap_or_else(|| self.backend.game_session_history(&self.game.key, 0).total_seconds);
        store_seconds.max(local_seconds)
    }

    fn online_history_card(
        &self,
        stats: Option<&GameLiveStats>,
        initial_loading: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let range = self.live_stats.range;
        let tabs = div()
            .flex()
            .items_center()
            .gap(rems(0.3))
            .children(ChartRange::ALL.into_iter().map(|option| {
                let active = option == range;
                div()
                    .id(("online-range", option as usize))
                    .px(rems(0.75))
                    .py(rems(0.28))
                    .rounded_full()
                    .cursor_pointer()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .bg(if active {
                        rgba(0xffffff28)
                    } else {
                        rgba(0xffffff10)
                    })
                    .text_color(if active {
                        rgb(0xf0f8f3)
                    } else {
                        rgb(0xb4c0ba)
                    })
                    .hover(move |s| {
                        s.bg(if active {
                            rgba(0xffffff32)
                        } else {
                            rgba(0xffffff1e)
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.live_stats.range = option;
                        cx.notify();
                    }))
                    .child(option.label())
            }));

        let points = stats.map(|s| s.series(range)).unwrap_or_default();
        if points.is_empty() {
            if initial_loading {
                const SKELETON_HEIGHTS: [f32; 24] = [
                    0.55, 0.72, 0.42, 0.30, 0.48, 0.68, 0.62, 0.36, 0.25, 0.44, 0.78, 0.66, 0.40,
                    0.32, 0.58, 0.70, 0.52, 0.34, 0.64, 0.85, 0.74, 0.46, 0.56, 0.76,
                ];
                return Some(
                    div()
                        .w_full()
                        .p(rems(1.1))
                        .rounded(rems(1.))
                        .bg(rgba(0xffffff0f))
                        .flex()
                        .flex_col()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(tabs)
                                .child(skeleton_pill(7.5, 1.0)),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(rems(11.5))
                                .flex()
                                .items_end()
                                .gap(rems(0.25))
                                .children(SKELETON_HEIGHTS.into_iter().map(|h| {
                                    div()
                                        .flex_1()
                                        .h(relative(h))
                                        .rounded(rems(0.25))
                                        .bg(rgba(0xffffff16))
                                })),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(skeleton_pill(3.5, 0.9))
                                .child(skeleton_pill(3.5, 0.9))
                                .child(skeleton_pill(3.5, 0.9)),
                        ),
                );
            }
            return None;
        }

        let max_players = points.iter().map(|p| p.players).max().unwrap_or(0);
        let min_players = points.iter().map(|p| p.players).min().unwrap_or(0);
        let floor = if matches!(range, ChartRange::All | ChartRange::Year1) {
            0
        } else {
            (min_players as f64 * 0.7) as u64
        };
        let span = max_players.saturating_sub(floor).max(1);

        let right_note = match range {
            ChartRange::Hours24 | ChartRange::Days7 => stats
                .and_then(|s| s.peak_window.as_ref())
                .map(|w| {
                    (
                        format!("Peak {:02}:00–{:02}:00", w.start_hour, w.end_hour),
                        Some(format!(
                            "Busiest local hours (7d) · ~{} avg",
                            compact_count(w.avg_players)
                        )),
                    )
                }),
            _ => (max_players > 0).then(|| {
                (
                    format!("Peak {}", compact_count(max_players)),
                    Some(format!("{} peak in selected range", format_commas(max_players))),
                )
            }),
        };

        let axis_start = points.first().map(|p| p.label.clone()).unwrap_or_default();
        let axis_mid = points
            .get(points.len() / 2)
            .map(|p| p.label.clone())
            .unwrap_or_default();
        let axis_end = points.last().map(|p| p.label.clone()).unwrap_or_default();
        let dense = points.len() > 24;

        Some(
            div()
                .w_full()
                .p(rems(1.1))
                .rounded(rems(1.))
                .bg(rgba(0xffffff0f))
                .flex()
                .flex_col()
                .gap(rems(0.75))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(tabs)
                        .when_some(right_note, |d, (text, tip)| {
                            let label = div()
                                .id("online-peak-note")
                                .text_color(rgb(0xb4c0ba))
                                .child(text)
                                .when_some(tip, |d, tip| {
                                    d.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                                });
                            d.child(label)
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .h(rems(11.5))
                        .flex()
                        .items_end()
                        .gap(rems(if dense { 0.2 } else { 0.3 }))
                        .children(points.iter().enumerate().map(|(idx, pt)| {
                            let ratio =
                                pt.players.saturating_sub(floor) as f32 / span as f32;
                            let is_peak = pt.players == max_players && max_players > 0;
                            let tip = format!(
                                "{} · {}",
                                pt.detail_label,
                                format_commas(pt.players)
                            );
                            div()
                                .id(("online-chart-bar", idx))
                                .flex_1()
                                .h_full()
                                .flex()
                                .items_end()
                                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                                .child(
                                    div()
                                        .w_full()
                                        .rounded(rems(if dense { 0.2 } else { 0.25 }))
                                        .bg(if is_peak {
                                            rgba(0xf0f8f3ff)
                                        } else {
                                            rgba(0xdce6e1b8)
                                        })
                                        .h(relative(ratio.clamp(0.08, 1.0))),
                                )
                        })),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_color(rgb(0x98a8a0))
                        .child(axis_start)
                        .child(axis_mid)
                        .child(axis_end),
                ),
        )
    }
}

fn skeleton_pill(width: f32, height: f32) -> Div {
    div()
        .w(rems(width))
        .h(rems(height))
        .rounded(rems(0.35))
        .bg(rgba(0xffffff1a))
}

fn steam_rank_pill(rank: &SteamRank) -> Stateful<Div> {
    let delta = rank.last_week_rank.and_then(|prev| {
        if prev > rank.rank {
            Some((format!("▲{}", prev - rank.rank), rgb(0x65d69a)))
        } else if prev < rank.rank {
            Some((format!("▼{}", rank.rank - prev), rgb(0xf4787b)))
        } else {
            None
        }
    });
    let tip = match rank.last_week_rank {
        Some(prev) if prev != rank.rank => format!("Steam #{} (last week #{prev})", rank.rank),
        _ => format!("Steam #{}", rank.rank),
    };
    div()
        .id("online-steam-rank")
        .flex()
        .items_center()
        .gap(rems(0.35))
        .px(rems(0.75))
        .py(rems(0.35))
        .rounded_full()
        .bg(rgba(0xffffff14))
        .text_color(rgb(0xf0f8f3))
        .font_weight(FontWeight::SEMIBOLD)
        .child(icon("steam").size(rems(1.)))
        .child(format!("#{}", rank.rank))
        .when_some(delta, |d, (text, color)| {
            d.child(
                div()
                    .text_color(color)
                    .font_weight(FontWeight::MEDIUM)
                    .child(text),
            )
        })
        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
}

fn metric_tile(
    id: &'static str,
    label: &'static str,
    value: Option<String>,
    sublabel: Option<String>,
    subcolor: Rgba,
    loading: bool,
    tip: Option<String>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .px(rems(1.05))
        .py(rems(0.85))
        .rounded(rems(0.95))
        .bg(rgba(0xffffff0f))
        .flex()
        .flex_col()
        .gap(rems(0.15))
        .child(div().text_color(rgb(0x98a8a0)).child(label))
        .child(if loading {
            skeleton_pill(6.5, 1.9).my(rems(0.15)).into_any_element()
        } else {
            div()
                .text_size(rems(1.9))
                .line_height(rems(2.15))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xf0f8f3))
                .child(value.unwrap_or_else(|| "—".into()))
                .into_any_element()
        })
        .when_some(sublabel.filter(|_| !loading), |d, text| {
            d.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(subcolor)
                    .child(text),
            )
        })
        .when_some(tip.filter(|_| !loading), |d, tip| {
            d.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
        })
}

fn reviews_skeleton_card() -> Div {
    const BARS: [f32; 12] = [
        0.35, 0.42, 0.30, 0.28, 0.38, 0.56, 0.48, 0.34, 0.66, 0.84, 0.30, 0.22,
    ];
    div()
        .flex_1()
        .min_w_0()
        .p(rems(1.1))
        .rounded(rems(1.))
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
                        .child("Reviews"),
                )
                .child(skeleton_pill(2.6, 1.0)),
        )
        .child(
            div()
                .w_full()
                .h(rems(5.5))
                .flex()
                .items_end()
                .gap(rems(0.25))
                .children(BARS.into_iter().map(|h| {
                    div()
                        .flex_1()
                        .h(relative(h))
                        .rounded(rems(0.2))
                        .bg(rgba(0xffffff16))
                })),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(skeleton_pill(2.5, 0.85))
                .child(skeleton_pill(2.5, 0.85)),
        )
}

fn playtime_skeleton_card() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .p(rems(1.1))
        .rounded(rems(1.))
        .bg(rgba(0xffffff0f))
        .flex()
        .flex_col()
        .justify_between()
        .gap(rems(0.75))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xf0f8f3))
                        .child("Playtime"),
                )
                .child(skeleton_pill(4.5, 0.95)),
        )
        .child(
            div()
                .flex()
                .gap(rems(1.5))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.25))
                        .child(div().text_color(rgb(0x98a8a0)).child("Median"))
                        .child(skeleton_pill(5., 1.75)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.25))
                        .child(div().text_color(rgb(0x98a8a0)).child("Avg"))
                        .child(skeleton_pill(5., 1.75)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(rems(0.4))
                .child(skeleton_pill(6., 0.9))
                .child(div().w_full().h(px(7.)).rounded_full().bg(rgba(0xffffff16))),
        )
}

fn review_momentum_card(rev: &ReviewMomentum) -> Div {
    let max_month = rev
        .months
        .iter()
        .map(|m| m.positive.saturating_add(m.negative))
        .max()
        .unwrap_or(1)
        .max(1);
    let score_pct = rev.recent_positive_pct.or(rev.all_time_positive_pct);
    let score_color = match score_pct {
        Some(p) if p >= 70.0 => rgb(0x65d69a),
        Some(p) if p < 50.0 => rgb(0xf4787b),
        _ => rgb(0xf0f8f3),
    };
    let score_tip = match (rev.recent_positive_pct, rev.all_time_positive_pct) {
        (Some(recent), Some(all)) => format!(
            "{recent:.1}% recent · {all:.1}% all-time · {} total",
            compact_count(rev.total_reviews)
        ),
        (_, Some(all)) => format!(
            "{all:.1}% positive · {} total",
            compact_count(rev.total_reviews)
        ),
        _ => format!("{} total reviews", compact_count(rev.total_reviews)),
    };
    let start_label = rev.months.first().map(|m| m.label.clone()).unwrap_or_default();
    let end_label = rev.months.last().map(|m| m.label.clone()).unwrap_or_default();

    div()
        .flex_1()
        .min_w_0()
        .p(rems(1.1))
        .rounded(rems(1.))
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
                        .child("Reviews"),
                )
                .when_some(score_pct, |d, pct| {
                    d.child(
                        div()
                            .id("online-review-score")
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(score_color)
                            .child(format!("{pct:.0}%"))
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(score_tip.clone())).into()),
                    )
                }),
        )
        .child(
            div()
                .w_full()
                .h(rems(5.5))
                .flex()
                .items_end()
                .gap(rems(0.25))
                .children(rev.months.iter().enumerate().map(|(idx, m)| {
                    let total = m.positive.saturating_add(m.negative);
                    let total_ratio = if total > 0 {
                        (total as f32 / max_month as f32).max(0.12)
                    } else {
                        0.0
                    };
                    let pos_share = if total > 0 {
                        m.positive as f32 / total as f32
                    } else {
                        0.0
                    };
                    let pct = (pos_share * 100.0).round() as u64;
                    let tip = format!(
                        "{} · +{} / −{} ({pct}%)",
                        m.label,
                        compact_count(m.positive),
                        compact_count(m.negative)
                    );
                    div()
                        .id(("online-rev-bar", idx))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_end()
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .child(if total == 0 {
                            div()
                                .w_full()
                                .h(px(2.))
                                .rounded(rems(0.15))
                                .bg(rgba(0xffffff18))
                        } else {
                            div()
                                .w_full()
                                .h(relative(total_ratio))
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .when(m.positive > 0, |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .flex_grow(pos_share.max(0.12))
                                            .min_h(px(2.))
                                            .rounded(rems(0.2))
                                            .bg(rgba(0x65d69acc)),
                                    )
                                })
                                .when(m.negative > 0, |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .flex_grow((1.0 - pos_share).max(0.12))
                                            .min_h(px(2.))
                                            .rounded(rems(0.2))
                                            .bg(rgba(0xf4787bcc)),
                                    )
                                })
                        })
                })),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .text_color(rgb(0x98a8a0))
                .child(start_label)
                .child(end_label),
        )
}

fn community_playtime_card(pt: &CommunityPlaytime, user_seconds: u64) -> Div {
    let median_secs = pt.median_minutes.saturating_mul(60);
    let avg_secs = pt.average_minutes.saturating_mul(60);
    let two_week_tip = (pt.two_weeks_median_minutes > 0).then(|| {
        format!(
            "2-week median: {}",
            format_hours(pt.two_weeks_median_minutes * 60)
        )
    });

    let comparison = (user_seconds > 0 && median_secs > 0).then(|| {
        let scale = avg_secs.max(median_secs).max(user_seconds) as f32;
        let user_ratio = (user_seconds as f32 / scale).clamp(0.05, 1.0);
        let median_ratio = (median_secs as f32 / scale).clamp(0.05, 0.98);
        let pct_of_median = ((user_seconds as f64 / median_secs as f64) * 100.0).round() as u64;
        let tip = format!(
            "Your {} vs {} Steam median",
            format_hours(user_seconds),
            format_hours(median_secs)
        );
        div()
            .id("online-playtime-compare")
            .flex()
            .flex_col()
            .gap(rems(0.4))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(0xf0f8f3))
                            .child(format!("You {}", format_hours(user_seconds))),
                    )
                    .child(
                        div()
                            .text_color(rgb(0x98a8a0))
                            .child(format!("{pct_of_median}%")),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(7.))
                    .rounded_full()
                    .bg(rgba(0xffffff18))
                    .child(
                        div()
                            .h_full()
                            .w(relative(user_ratio))
                            .rounded_full()
                            .bg(rgba(0xf0f8f3dd)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(-2.))
                            .left(relative(median_ratio))
                            .w(px(2.))
                            .h(px(11.))
                            .rounded_full()
                            .bg(rgba(0xffffffbb)),
                    ),
            )
    });

    div()
        .flex_1()
        .min_w_0()
        .p(rems(1.1))
        .rounded(rems(1.))
        .bg(rgba(0xffffff0f))
        .flex()
        .flex_col()
        .justify_between()
        .gap(rems(0.75))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.4))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xf0f8f3))
                        .child("Playtime"),
                )
                .when_some(pt.owners_range.clone(), |d, owners| {
                    d.child(
                        div()
                            .id("online-owners-est")
                            .text_color(rgb(0x98a8a0))
                            .child(owners)
                            .tooltip(|_, cx| {
                                cx.new(|_| Tooltip("Estimated Steam owners (SteamSpy)".into()))
                                    .into()
                            }),
                    )
                }),
        )
        .child(
            div()
                .id("online-playtime-nums")
                .flex()
                .gap(rems(1.6))
                .when_some(two_week_tip, |d, tip| {
                    d.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                })
                .when(median_secs > 0, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.15))
                            .child(div().text_color(rgb(0x98a8a0)).child("Median"))
                            .child(
                                div()
                                    .text_size(rems(1.75))
                                    .line_height(rems(2.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f8f3))
                                    .child(format_hours(median_secs)),
                            ),
                    )
                })
                .when(avg_secs > 0, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.15))
                            .child(div().text_color(rgb(0x98a8a0)).child("Avg"))
                            .child(
                                div()
                                    .text_size(rems(1.75))
                                    .line_height(rems(2.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f8f3))
                                    .child(format_hours(avg_secs)),
                            ),
                    )
                }),
        )
        .when_some(comparison, |d, bar| d.child(bar))
}

fn external_link_pill(id: &'static str, label: &'static str, url: String) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(rems(0.35))
        .px(rems(0.85))
        .py(rems(0.4))
        .rounded_full()
        .cursor_pointer()
        .bg(rgba(0xffffff14))
        .text_color(rgb(0xf0f8f3))
        .hover(|s| s.bg(rgba(0xffffff24)))
        .child(label)
        .child(icon("external").size(rems(0.9)))
        .on_click(move |_, _, cx| cx.open_url(&url))
}

pub(super) fn format_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_commas;

    #[test]
    fn formats_commas_for_counts() {
        assert_eq!(format_commas(0), "0");
        assert_eq!(format_commas(999), "999");
        assert_eq!(format_commas(1_000), "1,000");
        assert_eq!(format_commas(24_032), "24,032");
        assert_eq!(format_commas(1_357_366), "1,357,366");
    }
}
