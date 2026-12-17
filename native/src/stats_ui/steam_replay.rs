use super::{
    REVIEW_SLIDES, StatsView,
    visuals::{
        DonutSegment, SkylineBar, animated_count_div, animated_donut_ring, animated_entrance,
        animated_meter_bar, animated_percentile_track, animated_skyline, animated_spectrum_bar,
        animated_stat_figure, fullscreen_backdrop, poster_art, stats_tooltip_builder,
    },
};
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
    game_sessions::{date_year, format_duration, format_hours, today_utc},
    steam::replay::{
        SteamReplay, SteamReplayError, available_years as steam_replay_years,
        web_url as steam_replay_web_url,
    },
};
use std::{collections::HashMap, sync::Arc};

const STEAM_BLUE: u32 = 0x66c0f4;
const STEAM_BLUE_BRIGHT: u32 = 0x8cd2fb;
const PLATFORM_COLORS: [u32; 6] = [
    0x66c0f4, 0xd88876, 0x89d6b3, 0xe8c47a, 0xa89cf0, 0x7fd4d4,
];

#[derive(Clone, Debug)]
pub(crate) enum SteamReplayState {
    Idle,
    Loading,
    Ready(SteamReplay),
    Error(SteamReplayError),
}

impl Launcher {
    fn steam_title_map(&self) -> HashMap<u32, String> {
        self.games
            .iter()
            .filter(|g| g.source.store == "steam")
            .filter_map(|g| g.source.id.parse::<u32>().ok().map(|id| (id, g.title.clone())))
            .collect()
    }

    pub(crate) fn open_steam_replay(
        &mut self,
        year: i32,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        let current_year = date_year(today_utc());
        let years = steam_replay_years(current_year);
        let target_year = if years.contains(&year) { year } else { years[0] };

        if !force_refresh
            && let Some(cached) = self.backend.cached_steam_replay(target_year)
        {
            if let Some(state) = self.stats_modal.as_mut() {
                state.steam_replay_request_id = state.steam_replay_request_id.wrapping_add(1);
                state.steam_replay = SteamReplayState::Ready(cached.clone());
                state.view = StatsView::SteamReplay {
                    year: target_year,
                    slide: 0,
                };
                state.hovered_bar = None;
                state.hovered_donut = None;
            }
            self.prefetch_steam_replay_covers(&cached, cx);
            cx.notify();
            return;
        }

        let request_id = if let Some(state) = self.stats_modal.as_mut() {
            state.steam_replay_request_id = state.steam_replay_request_id.wrapping_add(1);
            state.steam_replay = SteamReplayState::Loading;
            state.view = StatsView::SteamReplay {
                year: target_year,
                slide: 0,
            };
            state.hovered_bar = None;
            state.hovered_donut = None;
            state.steam_replay_request_id
        } else {
            return;
        };
        cx.notify();

        let backend = self.backend.clone();
        let known_titles = self.steam_title_map();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.fetch_steam_replay(target_year, &known_titles, force_refresh)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let is_current = this
                    .stats_modal
                    .as_ref()
                    .is_some_and(|s| s.steam_replay_request_id == request_id);
                if !is_current {
                    return;
                }
                match result {
                    Ok(replay) => {
                        if let Some(state) = this.stats_modal.as_mut() {
                            state.steam_replay = SteamReplayState::Ready(replay.clone());
                        }
                        this.prefetch_steam_replay_covers(&replay, cx);
                    }
                    Err(error) => {
                        if let Some(state) = this.stats_modal.as_mut() {
                            state.steam_replay = SteamReplayState::Error(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prefetch_steam_replay_covers(&mut self, replay: &SteamReplay, cx: &mut Context<Self>) {
        let mut to_fetch = Vec::new();
        for game in replay.top_games.iter().take(5) {
            let key = format!("steam:{}", game.appid);
            if let Some(index) = self.games.iter().position(|g| g.source.key == key) {
                artwork::request(self, index, cx);
                if self.game_cover_image(&key).is_some() {
                    continue;
                }
            }
            let already_loaded = self
                .stats_modal
                .as_ref()
                .is_some_and(|s| s.steam_covers.contains_key(&game.appid));
            if !already_loaded
                && let Some(url) = game.cover_url.clone()
            {
                to_fetch.push((game.appid, url));
            }
        }
        if to_fetch.is_empty() {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let loaded: Vec<(u32, Arc<RenderImage>)> = cx
                .background_executor()
                .spawn(async move {
                    to_fetch
                        .into_iter()
                        .filter_map(|(appid, url)| {
                            backend.steam_replay_cover(&url).ok().map(|img| (appid, img))
                        })
                        .collect()
                })
                .await;
            if loaded.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = this.stats_modal.as_mut() {
                    for (appid, img) in loaded {
                        state.steam_covers.insert(appid, img);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn steam_replay_cover_image(&self, appid: u32) -> Option<Arc<RenderImage>> {
        let key = format!("steam:{appid}");
        self.game_cover_image(&key).or_else(|| {
            self.stats_modal
                .as_ref()
                .and_then(|s| s.steam_covers.get(&appid).cloned())
        })
    }

    fn blurred_steam_replay_cover(&mut self, appid: u32) -> Option<Arc<RenderImage>> {
        let cache_key = format!("steam-replay:{appid}");
        if let Some(cached) = self
            .stats_modal
            .as_ref()
            .and_then(|s| s.blur_cache.get(&cache_key).cloned())
        {
            return Some(cached);
        }
        let image = self.steam_replay_cover_image(appid)?;
        let blurred = artwork::blurred_render(&image)?;
        if let Some(state) = self.stats_modal.as_mut() {
            state.blur_cache.insert(cache_key, blurred.clone());
        }
        Some(blurred)
    }

    fn export_steam_replay_png(&mut self, cx: &mut Context<Self>) {
        let Some(replay) = self.stats_modal.as_ref().and_then(|s| {
            if s.exporting {
                return None;
            }
            match &s.steam_replay {
                SteamReplayState::Ready(r) => Some(r.clone()),
                _ => None,
            }
        }) else {
            return;
        };
        let covers: Vec<image_codec::RgbaImage> = replay
            .top_games
            .iter()
            .take(3)
            .filter_map(|g| self.steam_replay_cover_image(g.appid))
            .filter_map(|img| extract_rgba(&img))
            .collect();
        let donut_slices: Vec<CardDonutSlice> = replay
            .platforms
            .iter()
            .take(4)
            .map(|p| CardDonutSlice {
                label: p.name.clone(),
                share_pct: p.share_pct,
            })
            .collect();
        let review = replay.to_year_in_review();
        let directory = dirs::picture_dir()
            .or_else(dirs::download_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| self.backend.data.clone());
        let filename = format!("steam-replay-{}.png", replay.year);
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
                            theme: CardTheme::Steam,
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
                        this.notice(format!("Saved Steam Replay card to {}", path.display()), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn steam_replay_fullscreen(
        &mut self,
        year: i32,
        slide: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.stats_modal.as_ref() else {
            return div().into_any_element();
        };
        let focus = state.focus.clone();
        let exporting = state.exporting;
        let load_state = state.steam_replay.clone();
        let hovered_bar = state.hovered_bar;
        let hovered_donut = state.hovered_donut;

        let ready_replay = match &load_state {
            SteamReplayState::Ready(r) if r.year == year => Some(r.clone()),
            _ => None,
        };

        let backdrop_appid = ready_replay.as_ref().and_then(|replay| match slide {
            0 | 1 | 4 => replay.top_games.first().map(|g| g.appid),
            2 => replay
                .top_games
                .get(1)
                .or_else(|| replay.top_games.first())
                .map(|g| g.appid),
            _ => replay
                .top_games
                .get(2)
                .or_else(|| replay.top_games.first())
                .map(|g| g.appid),
        });
        let blurred_backdrop = backdrop_appid.and_then(|id| self.blurred_steam_replay_cover(id));

        let is_ready = ready_replay.is_some();

        let anim_epoch = (year.unsigned_abs() as usize) * 16 + slide;

        let stage_body = if let Some(replay) = ready_replay.as_ref() {
            let covers: HashMap<u32, Arc<RenderImage>> = replay
                .top_games
                .iter()
                .take(5)
                .filter_map(|g| {
                    self.steam_replay_cover_image(g.appid)
                        .map(|img| (g.appid, img))
                })
                .collect();
            match slide {
                0 => steam_chapter_overview(replay, &covers, anim_epoch),
                1 => steam_chapter_top_game(replay, &covers, anim_epoch),
                2 => steam_chapter_top_five(replay, &covers, anim_epoch),
                3 => steam_chapter_rhythm(replay, anim_epoch, hovered_bar, hovered_donut, cx),
                _ => steam_chapter_collage(replay, &covers, exporting, anim_epoch, cx),
            }
        } else {
            match &load_state {
                SteamReplayState::Loading | SteamReplayState::Idle | SteamReplayState::Ready(_) => {
                    steam_loading_stage(year)
                }
                SteamReplayState::Error(error) => steam_error_stage(year, error, cx),
            }
        };

        let top_bar = self.minimal_replay_top_bar(window, cx);

        div()
            .id("steam-replay-fullscreen")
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
            .child(fullscreen_backdrop(blurred_backdrop, 0x09111bd2, 0x060a10f2))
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
                            .id("sr-stage-scroll")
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
                    .when(is_ready, |d| {
                        d.child(chapter_scrubber(slide, STEAM_BLUE, cx))
                    }),
            )
            .child(top_bar)
            .into_any_element()
    }
}

pub(super) fn chapter_scrubber(
    slide: usize,
    accent: u32,
    cx: &mut Context<Launcher>,
) -> Div {
    div()
        .flex_none()
        .w_full()
        .max_w(rems(108.))
        .mx_auto()
        .pt(rems(1.3))
        .flex()
        .items_center()
        .gap(rems(1.8))
        .child(
            text_button_base("chapter-prev", "Previous")
                .min_h(rems(3.4))
                .px(rems(1.6))
                .text_size(rems(1.18))
                .font_weight(FontWeight::MEDIUM)
                .rounded_full()
                .bg(rgba(0xffffff14))
                .text_color(rgb(theme::TEXT_PRIMARY))
                .when(slide == 0, |d| d.opacity(0.3).cursor_default())
                .when(slide > 0, |d| {
                    d.hover(|s| s.bg(rgba(0xffffff24)).text_color(rgb(theme::TEXT_HI)))
                        .on_click(cx.listener(|this, _, _, cx| {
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
                .flex_1()
                .flex()
                .items_center()
                .gap(rems(0.6))
                .children((0..REVIEW_SLIDES).map(|idx| {
                    let active = idx == slide;
                    let past = idx < slide;
                    div()
                        .id(("chapter-bar", idx))
                        .flex_1()
                        .py(rems(0.75))
                        .cursor_pointer()
                        .child(
                            div()
                                .w_full()
                                .h(rems(if active { 0.45 } else { 0.3 }))
                                .rounded_full()
                                .bg(if active {
                                    rgb(accent)
                                } else if past {
                                    rgba((accent << 8) | 0x70)
                                } else {
                                    rgba(0xffffff24)
                                }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this
                                .stats_modal
                                .as_mut()
                                .is_some_and(|s| s.jump_review_slide(idx))
                            {
                                cx.notify();
                            }
                        }))
                })),
        )
        .child(
            text_button_base(
                "chapter-next",
                if slide + 1 == REVIEW_SLIDES {
                    "Done"
                } else {
                    "Next"
                },
            )
            .min_h(rems(3.4))
            .px(rems(1.75))
            .text_size(rems(1.18))
            .font_weight(FontWeight::SEMIBOLD)
            .rounded_full()
            .bg(rgba((accent << 8) | 0x3a))
            .text_color(rgb(theme::TEXT_HI))
            .hover(move |s| s.bg(rgba((accent << 8) | 0x56)))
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
        )
}

fn steam_loading_stage(year: i32) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(rems(1.))
        .child(header::spinner("sr-loading-spin", 2.4))
        .child(
            div()
                .text_size(rems(1.6))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(format!("Loading Steam Replay {year}")),
        )
}

fn steam_error_stage(year: i32, error: &SteamReplayError, cx: &mut Context<Launcher>) -> Div {
    let (title, detail, open_url, show_retry) = match error {
        SteamReplayError::Private { steam_id, year } => (
            format!("Steam Replay {year} is private"),
            "Set Replay visibility to Public on Steam, then retry.".into(),
            Some(steam_replay_web_url(steam_id, *year)),
            true,
        ),
        SteamReplayError::NotAvailable { steam_id, year } => (
            format!("No Steam Replay for {year}"),
            "Try another year from the overview or open Steam directly.".into(),
            Some(steam_replay_web_url(steam_id, *year)),
            true,
        ),
        SteamReplayError::NoAccount => (
            "No local Steam account found".into(),
            "Sign in to Steam or configure it in Providers.".into(),
            Some("https://store.steampowered.com/replay".into()),
            false,
        ),
        SteamReplayError::Network(msg) => (
            format!("Steam Replay {year} unavailable"),
            msg.clone(),
            None,
            true,
        ),
    };

    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(rems(1.))
        .max_w(rems(34.))
        .child(
            div()
                .text_size(rems(2.2))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_HI))
                .text_center()
                .child(title),
        )
        .child(
            div()
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .text_color(rgb(theme::TEXT_MID))
                .text_center()
                .whitespace_normal()
                .child(detail),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.75))
                .pt(rems(0.5))
                .when_some(open_url, |d, url| {
                    d.child(
                        text_button_base("sr-err-open", "Open on Steam")
                            .rounded_full()
                            .bg(rgba(0x66c0f438))
                            .text_color(rgb(theme::TEXT_HI))
                            .hover(|s| s.bg(rgba(0x66c0f452)))
                            .child(icon("external").size(rems(0.95)).text_color(rgb(theme::TEXT_HI)))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                })
                .when(show_retry, |d| {
                    d.child(
                        text_button_base("sr-err-retry", "Retry")
                            .rounded_full()
                            .bg(rgba(0xffffff18))
                            .text_color(rgb(theme::TEXT_HI))
                            .hover(|s| s.bg(rgba(0xffffff2c)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_steam_replay(year, true, cx);
                            })),
                    )
                }),
        )
}

fn steam_chapter_overview(
    replay: &SteamReplay,
    covers: &HashMap<u32, Arc<RenderImage>>,
    epoch: usize,
) -> Div {
    let m = &replay.median_comparison;
    let has_medians = m.games_played_pct > 0 || m.achievements_pct > 0 || m.game_streak_pct > 0;
    let fan_games: Vec<Option<Arc<RenderImage>>> = replay
        .top_games
        .iter()
        .take(3)
        .map(|g| covers.get(&g.appid).cloned())
        .collect();

    let hero_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(3.5))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(rems(1.6))
                .child(animated_entrance(
                    ("sr-ov-hero", epoch),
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
                                .text_color(rgb(STEAM_BLUE_BRIGHT))
                                .child(format!("Steam Replay {}", replay.year)),
                        )
                        .child(animated_count_div(
                            ("sr-ov-hours", epoch),
                            replay.total_seconds,
                            40,
                            920,
                            8.6,
                            Some(8.6),
                            theme::TEXT_HI,
                            format_hours,
                        )),
                ))
                .child(animated_entrance(
                    ("sr-ov-figs", epoch),
                    120,
                    580,
                    20.,
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(3.8))
                        .pt(rems(1.))
                        .when(replay.total_sessions > 0, |d| {
                            d.child(animated_stat_figure(
                                ("sr-ov-sess", epoch),
                                u64::from(replay.total_sessions),
                                "Sessions",
                                None,
                                120,
                                |n| n.to_string(),
                            ))
                        })
                        .when(replay.games_played > 0, |d| {
                            d.child(animated_stat_figure(
                                ("sr-ov-games", epoch),
                                replay.games_played as u64,
                                "Games",
                                None,
                                180,
                                |n| n.to_string(),
                            ))
                        })
                        .when(replay.longest_streak_days > 0, |d| {
                            d.child(animated_stat_figure(
                                ("sr-ov-streak", epoch),
                                u64::from(replay.longest_streak_days),
                                "Streak",
                                None,
                                240,
                                |n| format!("{n}d"),
                            ))
                        })
                        .when(replay.total_achievements > 0, |d| {
                            d.child(animated_stat_figure(
                                ("sr-ov-ach", epoch),
                                u64::from(replay.total_achievements),
                                "Achievements",
                                (replay.rare_achievements > 0).then_some(theme::ACCENT),
                                300,
                                |n| n.to_string(),
                            ))
                        }),
                )),
        )
        .when(!fan_games.is_empty(), |d| {
            d.child(animated_entrance(
                ("sr-ov-fan", epoch),
                90,
                680,
                30.,
                div()
                    .relative()
                    .w(rems(32.))
                    .h(rems(26.5))
                    .flex_none()
                    .when_some(fan_games.get(2).cloned(), |d, img_opt| {
                        d.child(
                            div()
                                .absolute()
                                .right_0()
                                .top(rems(3.4))
                                .opacity(0.72)
                                .child(poster_art(img_opt, 14., 20.8, 1.5, None)),
                        )
                    })
                    .when_some(fan_games.get(1).cloned(), |d, img_opt| {
                        d.child(
                            div()
                                .absolute()
                                .left(rems(8.2))
                                .top(rems(1.7))
                                .opacity(0.88)
                                .child(poster_art(img_opt, 15.2, 22.6, 1.6, None)),
                        )
                    })
                    .when_some(fan_games.first().cloned(), |d, img_opt| {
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
                                    Some(("sr-ov-sheen", epoch).into()),
                                )),
                        )
                    }),
            ))
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(3.8))
        .child(hero_row)
        .when(has_medians, |d| {
            d.child(
                div()
                    .w_full()
                    .pt(rems(0.6))
                    .flex()
                    .gap(rems(2.6))
                    .when(m.games_played_pct > 0, |d| {
                        d.child(animated_percentile_track(
                            ("sr-pct-games", epoch),
                            ("sr-pct-games-h", epoch),
                            "Games",
                            format!("{} vs {}", replay.games_played, m.games_played_avg),
                            m.games_played_pct,
                            STEAM_BLUE,
                            format!(
                                "You played {} games vs Steam median of {}",
                                replay.games_played, m.games_played_avg
                            ),
                        ))
                    })
                    .when(m.achievements_pct > 0, |d| {
                        d.child(animated_percentile_track(
                            ("sr-pct-ach", epoch),
                            ("sr-pct-ach-h", epoch),
                            "Achievements",
                            format!("{} vs {}", replay.total_achievements, m.achievements_avg),
                            m.achievements_pct,
                            theme::ACCENT,
                            format!(
                                "You unlocked {} achievements vs Steam median of {}",
                                replay.total_achievements, m.achievements_avg
                            ),
                        ))
                    })
                    .when(m.game_streak_pct > 0, |d| {
                        d.child(animated_percentile_track(
                            ("sr-pct-streak", epoch),
                            ("sr-pct-streak-h", epoch),
                            "Streak",
                            format!("{}d vs {}d", replay.longest_streak_days, m.game_streak_avg),
                            m.game_streak_pct,
                            0x89d6b3,
                            format!(
                                "Longest streak of {} days vs Steam median of {} days",
                                replay.longest_streak_days, m.game_streak_avg
                            ),
                        ))
                    }),
            )
        })
}

fn steam_chapter_top_game(
    replay: &SteamReplay,
    covers: &HashMap<u32, Arc<RenderImage>>,
    epoch: usize,
) -> Div {
    let Some(top) = replay.top_games.first() else {
        return div()
            .text_size(rems(2.2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::TEXT_MID))
            .child("No top game recorded");
    };
    let cover = covers.get(&top.appid).cloned();
    let share_frac = (top.share_pct / 100.).clamp(0., 1.);
    let share_round = top.share_pct.round() as u32;

    div()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(rems(6.))
        .child(animated_entrance(
            ("sr-top1-poster", epoch),
            0,
            600,
            26.,
            poster_art(cover, 20.5, 30.5, 2.0, Some(("sr-top1-sheen", epoch).into())),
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
                    ("sr-top1-title", epoch),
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
                                .text_color(rgb(STEAM_BLUE_BRIGHT))
                                .child(if top.new_this_year {
                                    format!("#1 in {} · New this year", replay.year)
                                } else {
                                    format!("#1 in {}", replay.year)
                                }),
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
                    ("sr-top1-ring", epoch),
                    150,
                    660,
                    18.,
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(3.5))
                        .child(animated_donut_ring(
                            ("sr-top1-donut", epoch),
                            ("sr-top1-pct", epoch),
                            13.5,
                            22.,
                            vec![DonutSegment {
                                fraction: share_frac,
                                color: STEAM_BLUE,
                            }],
                            share_round,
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
                                    ("sr-top1-hours", epoch),
                                    top.playtime_seconds,
                                    "Total playtime",
                                    Some(STEAM_BLUE_BRIGHT),
                                    100,
                                    format_hours,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap(rems(2.6))
                                        .child(animated_stat_figure(
                                            ("sr-top1-sess", epoch),
                                            u64::from(top.sessions),
                                            "Sessions",
                                            None,
                                            180,
                                            |n| n.to_string(),
                                        ))
                                        .when(top.longest_streak_days > 1, |d| {
                                            d.child(animated_stat_figure(
                                                ("sr-top1-strk", epoch),
                                                u64::from(top.longest_streak_days),
                                                "Streak",
                                                Some(theme::ACCENT),
                                                240,
                                                |n| format!("{n}d"),
                                            ))
                                        }),
                                ),
                        ),
                )),
        )
}

fn steam_chapter_top_five(
    replay: &SteamReplay,
    covers: &HashMap<u32, Arc<RenderImage>>,
    epoch: usize,
) -> Div {
    let max_secs = replay
        .top_games
        .first()
        .map_or(1, |g| g.playtime_seconds.max(1));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(2.6))
        .child(animated_entrance(
            ("sr-top5-head", epoch),
            0,
            480,
            14.,
            div()
                .text_size(rems(3.2))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(format!("Top games of {}", replay.year)),
        ))
        .child(
            div()
                .w_full()
                .flex()
                .items_end()
                .gap(rems(2.4))
                .children(
                    replay
                        .top_games
                        .iter()
                        .take(5)
                        .enumerate()
                        .map(|(idx, game)| {
                            let ratio =
                                (game.playtime_seconds as f32 / max_secs as f32).clamp(0.08, 1.);
                            let cover = covers.get(&game.appid).cloned();
                            let accent = if idx == 0 {
                                STEAM_BLUE
                            } else if idx == 1 {
                                theme::ACCENT
                            } else {
                                0xb6c8d8
                            };
                            let poster_h = if idx == 0 { 22.5 } else { 19.5 };
                            let mut tip_details = vec![format!("{:.1}% of year", game.share_pct)];
                            if game.sessions > 0 {
                                tip_details.push(format!("{} sessions", game.sessions));
                            }
                            if game.longest_streak_days > 1 {
                                tip_details.push(format!("{}d streak", game.longest_streak_days));
                            }
                            animated_entrance(
                                ("sr-top5-card", epoch * 8 + idx),
                                (idx as u64) * 70,
                                560,
                                24.,
                                div()
                                    .id(("sr-top5-hover", idx))
                                    .flex_1()
                                    .min_w_0()
                                    .p(rems(0.55))
                                    .m(rems(-0.55))
                                    .rounded(rems(1.6))
                                    .hover(|s| s.bg(rgba(0xffffff0e)))
                                    .tooltip(stats_tooltip_builder(
                                        game.title.clone(),
                                        Some((format_duration(game.playtime_seconds), accent)),
                                        tip_details,
                                    ))
                                    .flex()
                                    .flex_col()
                                    .gap(rems(1.0))
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(rems(poster_h))
                                            .rounded(rems(1.35))
                                            .overflow_hidden()
                                            .bg(rgba(0xffffff0c))
                                            .shadow(vec![BoxShadow {
                                                color: rgba(0x00000088).into(),
                                                offset: point(px(0.), px(12.)),
                                                blur_radius: px(28.),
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
                                                    .text_size(rems(1.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(accent))
                                                    .child(format!("#{}", idx + 1)),
                                            )
                                            .child(animated_count_div(
                                                ("sr-top5-hrs", epoch * 8 + idx),
                                                game.playtime_seconds,
                                                (idx as u64) * 70 + 80,
                                                720,
                                                1.3,
                                                None,
                                                theme::TEXT_HI,
                                                format_duration,
                                            )),
                                    )
                                    .child(animated_meter_bar(
                                        ("sr-top5-bar", epoch * 8 + idx),
                                        game.title.clone(),
                                        format!("{:.0}%", game.share_pct),
                                        ratio,
                                        accent,
                                        (idx as u64) * 70 + 120,
                                        false,
                                        None,
                                    )),
                            )
                        }),
                ),
        )
}

fn steam_chapter_rhythm(
    replay: &SteamReplay,
    epoch: usize,
    hovered_bar: Option<usize>,
    hovered_donut: Option<usize>,
    cx: &mut Context<Launcher>,
) -> Div {
    let max_secs = replay
        .monthly
        .iter()
        .map(|m| m.playtime_seconds)
        .max()
        .unwrap_or(0);
    let full_months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let bars: Vec<SkylineBar> = replay
        .monthly
        .iter()
        .map(|m| {
            let is_peak = max_secs > 0 && m.playtime_seconds == max_secs;
            let full_name = full_months
                .get(m.month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or(&m.label);
            let mut details = Vec::new();
            if m.sessions > 0 || m.game_count > 0 {
                let mut parts = Vec::new();
                if m.sessions > 0 {
                    parts.push(format!("{} sessions", m.sessions));
                }
                if m.game_count > 0 {
                    parts.push(format!(
                        "{} {}",
                        m.game_count,
                        if m.game_count == 1 { "game" } else { "games" }
                    ));
                }
                details.push(parts.join(" · "));
            }
            if let Some(top) = &m.top_game_title {
                details.push(format!("Top game · {top}"));
            }
            let dur = format_duration(m.playtime_seconds);
            SkylineBar {
                label: m.label.clone(),
                value: m.playtime_seconds,
                highlight: is_peak,
                peak_note: is_peak.then(|| dur.clone()),
                value_note: (m.playtime_seconds > 0).then(|| dur.clone()),
                tooltip_title: format!("{full_name} {}", replay.year),
                tooltip_value: if m.playtime_seconds > 0 {
                    dur
                } else {
                    "No playtime".into()
                },
                tooltip_details: details,
            }
        })
        .collect();

    let header_note: Option<String> = hovered_bar
        .and_then(|idx| replay.monthly.get(idx))
        .map(|m| {
            let full_name = full_months
                .get(m.month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or(&m.label);
            let dur = format_duration(m.playtime_seconds);
            match (&m.top_game_title, m.sessions) {
                (Some(g), s) if s > 0 => format!("{full_name} · {dur} · {s} sess. · {g}"),
                (Some(g), _) => format!("{full_name} · {dur} · {g}"),
                (None, s) if s > 0 => format!("{full_name} · {dur} · {s} sess."),
                _ => format!("{full_name} · {dur}"),
            }
        })
        .or_else(|| {
            replay.peak_month().map(|(month, secs, top_game)| match top_game {
                Some(g) => format!("Peak {month} · {} · {g}", format_duration(secs)),
                None => format!("Peak {month} · {}", format_duration(secs)),
            })
        });

    let total_platform_pct: f32 = replay
        .platforms
        .iter()
        .map(|p| p.share_pct)
        .sum::<f32>()
        .max(1.);
    let donut_segments: Vec<DonutSegment> = replay
        .platforms
        .iter()
        .enumerate()
        .map(|(i, p)| DonutSegment {
            fraction: p.share_pct / total_platform_pct,
            color: PLATFORM_COLORS[i % PLATFORM_COLORS.len()],
        })
        .collect();
    let top_platform = replay.platforms.first();
    let active_donut_override = hovered_donut
        .and_then(|idx| replay.platforms.get(idx))
        .map(|p| (p.share_pct.round() as u32, p.name.clone()));
    let max_tag_weight = replay
        .top_tags
        .first()
        .map_or(1., |t| t.weight.max(0.01));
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
                                .child("Playtime rhythm"),
                        )
                        .when_some(header_note, |d, note| {
                            d.child(
                                div()
                                    .text_size(rems(1.22))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(STEAM_BLUE_BRIGHT))
                                    .child(note),
                            )
                        }),
                )
                .child(animated_skyline(
                    ("sr-skyline", epoch),
                    bars,
                    10.2,
                    STEAM_BLUE,
                    hovered_bar,
                    weak.clone(),
                )),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(rems(5.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(rems(1.6))
                        .when(!donut_segments.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(2.4))
                                    .child(animated_donut_ring(
                                        ("sr-plat-donut", epoch),
                                        ("sr-plat-pct", epoch),
                                        12.2,
                                        19.,
                                        donut_segments,
                                        top_platform
                                            .map_or(0, |p| p.share_pct.round() as u32),
                                        top_platform
                                            .map(|p| p.name.clone())
                                            .unwrap_or_default(),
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
                                            .children(replay.platforms.iter().take(4).enumerate().map(
                                                |(i, p)| {
                                                    let color =
                                                        PLATFORM_COLORS[i % PLATFORM_COLORS.len()];
                                                    let row_weak = weak.clone();
                                                    let active = hovered_donut == Some(i);
                                                    div()
                                                        .id(("sr-plat-row", i))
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
                                                                if let Some(s) = this.stats_modal.as_mut() {
                                                                    if *entered {
                                                                        s.hovered_donut = Some(i);
                                                                    } else if s.hovered_donut == Some(i) {
                                                                        s.hovered_donut = None;
                                                                    }
                                                                    cx.notify();
                                                                }
                                                            });
                                                        })
                                                        .tooltip(stats_tooltip_builder(
                                                            p.name.clone(),
                                                            Some((format!("{:.1}%", p.share_pct), color)),
                                                            vec![format!("{} sessions on {}", p.sessions, p.name)],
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
                                                                        .child(p.name.clone()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(rems(1.2))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(theme::TEXT_MID))
                                                                .child(format!(
                                                                    "{:.0}% · {} sess.",
                                                                    p.share_pct, p.sessions
                                                                )),
                                                        )
                                                },
                                            ))
                                            .when(replay.controller_pct > 0.05, |d| {
                                                d.child(
                                                    div()
                                                        .pt(rems(0.2))
                                                        .text_size(rems(1.15))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(theme::TEXT_MID))
                                                        .child(format!(
                                                            "Controller · {:.1}%",
                                                            replay.controller_pct
                                                        )),
                                                )
                                            }),
                                    ),
                            )
                        })
                        .when_some(replay.release_distribution.as_ref(), |d, dist| {
                            d.child(animated_spectrum_bar(
                                ("sr-era-bar", epoch),
                                vec![
                                    (
                                        format!("New {}", replay.year),
                                        dist.new_releases_pct,
                                        STEAM_BLUE,
                                        format!("Games released in {}", replay.year),
                                    ),
                                    (
                                        "Recent".into(),
                                        dist.recent_releases_pct,
                                        theme::ACCENT,
                                        format!(
                                            "Games released in the last {} years",
                                            dist.recent_cutoff_year.max(1)
                                        ),
                                    ),
                                    (
                                        "Classic".into(),
                                        dist.classic_releases_pct,
                                        0x89d6b3,
                                        format!(
                                            "Games released more than {} years ago",
                                            dist.recent_cutoff_year.max(1)
                                        ),
                                    ),
                                ],
                            ))
                        }),
                )
                .when(!replay.top_tags.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.6))
                            .children(replay.top_tags.iter().take(5).enumerate().map(
                                |(idx, tag)| {
                                    let ratio = (tag.weight / max_tag_weight).clamp(0.12, 1.);
                                    let color = if idx == 0 {
                                        STEAM_BLUE
                                    } else if idx == 1 {
                                        theme::ACCENT
                                    } else {
                                        0x9cb4c8
                                    };
                                    animated_meter_bar(
                                        ("sr-tag-bar", epoch * 8 + idx),
                                        tag.name.clone(),
                                        String::new(),
                                        ratio,
                                        color,
                                        (idx as u64) * 55,
                                        true,
                                        Some((
                                            tag.name.clone(),
                                            Some((format!("#{}", idx + 1), color)),
                                            vec![format!(
                                                "Top {} tag in your {} Steam library",
                                                idx + 1,
                                                replay.year
                                            )],
                                        )),
                                    )
                                },
                            )),
                    )
                }),
        )
}

fn steam_chapter_collage(
    replay: &SteamReplay,
    covers: &HashMap<u32, Arc<RenderImage>>,
    exporting: bool,
    epoch: usize,
    cx: &mut Context<Launcher>,
) -> Div {
    let c = &replay.community;
    let community_parts: Vec<String> = [
        (c.written_reviews, "review", "reviews"),
        (c.badges_earned, "badge", "badges"),
        (c.friends_added, "friend", "friends"),
        (c.gifts_sent, "gift", "gifts"),
        (c.workshop_subscriptions, "workshop", "workshop"),
        (c.screenshots_shared, "screenshot", "screenshots"),
        (c.guides_submitted, "guide", "guides"),
        (c.forum_posts, "post", "posts"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, singular, plural)| {
        format!("{n} {}", if n == 1 { singular } else { plural })
    })
    .collect();

    let web_url = replay.web_url();

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(rems(2.2))
        .when(!replay.top_games.is_empty(), |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .gap(rems(2.0))
                    .children(replay.top_games.iter().take(5).enumerate().map(|(idx, g)| {
                        let cover = covers.get(&g.appid).cloned();
                        animated_entrance(
                            ("sr-collage", epoch * 8 + idx),
                            (idx as u64) * 55,
                            520,
                            18.,
                            div()
                                .id(("sr-collage-hover", idx))
                                .flex_1()
                                .min_w_0()
                                .h(rems(19.5))
                                .rounded(rems(1.35))
                                .overflow_hidden()
                                .bg(rgba(0xffffff0c))
                                .tooltip(stats_tooltip_builder(
                                    g.title.clone(),
                                    Some((format_duration(g.playtime_seconds), STEAM_BLUE_BRIGHT)),
                                    vec![format!("#{} · {:.1}% of year", idx + 1, g.share_pct)],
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
        .child(animated_entrance(
            ("sr-snap-nums", epoch),
            120,
            560,
            18.,
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(rems(4.))
                .child(animated_stat_figure(
                    ("sr-snap-h", epoch),
                    replay.total_seconds,
                    "Playtime",
                    Some(STEAM_BLUE_BRIGHT),
                    80,
                    format_hours,
                ))
                .child(animated_stat_figure(
                    ("sr-snap-g", epoch),
                    replay.games_played as u64,
                    "Games",
                    None,
                    140,
                    |n| n.to_string(),
                ))
                .child(animated_stat_figure(
                    ("sr-snap-s", epoch),
                    u64::from(replay.total_sessions),
                    "Sessions",
                    None,
                    200,
                    |n| n.to_string(),
                ))
                .child(animated_stat_figure(
                    ("sr-snap-a", epoch),
                    u64::from(replay.total_achievements),
                    "Achievements",
                    Some(theme::ACCENT),
                    260,
                    |n| n.to_string(),
                ))
                .child(animated_stat_figure(
                    ("sr-snap-d", epoch),
                    u64::from(replay.longest_streak_days),
                    "Streak",
                    None,
                    320,
                    |n| format!("{n}d"),
                )),
        ))
        .when(!community_parts.is_empty(), |d| {
            d.child(
                div()
                    .text_size(rems(1.18))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_MID))
                    .child(community_parts.join("  ·  ")),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(1.))
                .pt(rems(0.4))
                .child(
                    text_button_base(
                        "sr-export-png",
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
                    .bg(rgb(STEAM_BLUE))
                    .text_color(rgb(0x09131c))
                    .font_weight(FontWeight::BOLD)
                    .hover(|s| s.bg(rgb(STEAM_BLUE_BRIGHT)))
                    .when(!exporting, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.export_steam_replay_png(cx);
                        }))
                    }),
                )
                .child(
                    text_button_base("sr-open-steam", "Open on Steam")
                        .min_h(rems(3.5))
                        .rounded_full()
                        .px(rems(1.55))
                        .text_size(rems(1.15))
                        .bg(rgba(0xffffff18))
                        .text_color(rgb(theme::TEXT_HI))
                        .hover(|s| s.bg(rgba(0xffffff2c)))
                        .child(icon("external").size(rems(0.95)).text_color(rgb(theme::TEXT_HI)))
                        .on_click(move |_, _, cx| cx.open_url(&web_url)),
                ),
        )
}
