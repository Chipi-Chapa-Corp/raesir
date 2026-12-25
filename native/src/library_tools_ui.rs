use crate::{
    CARD_TITLE_FONT_SIZE, Launcher, STORE_NAMES, STORES, UninstallTarget, artwork,
    header::{self, button as icon_button, button_tooltip},
    icons::icon,
    library::{LibrarySort, LibraryViewMode, fuzzy_match_score},
    stats_card_export::{
        TierlistExportInput, TierlistExportItem, TierlistExportLane, extract_rgba,
        save_tierlist_png,
    },
    theme,
    views::{choice_chip, input_container, modal, text_button},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::sync::{COMPLETION_STATUSES, DEFAULT_TIERLIST_ID, TIER_GRADES};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) struct QuickLaunchState {
    pub query: Entity<EditableTextState>,
    pub selected: usize,
    pub _sub: Subscription,
}

pub(crate) struct WhatToPlayState {
    pub installed_only: bool,
    pub unfinished_only: bool,
    pub backlog_only: bool,
    pub max_hours: Option<f32>,
    pub picked_key: Option<String>,
    pub seed: u64,
}

impl Default for WhatToPlayState {
    fn default() -> Self {
        Self {
            installed_only: true,
            unfinished_only: true,
            backlog_only: false,
            max_hours: None,
            picked_key: None,
            seed: raesir_backend::util::unix_now(),
        }
    }
}

pub(crate) enum TierlistNameMode {
    Create,
    Rename(String),
}

pub(crate) struct TierlistNameEditor {
    pub mode: TierlistNameMode,
    pub input: Entity<EditableTextState>,
    pub _sub: Subscription,
}

pub(crate) struct TierlistState {
    pub active_id: String,
    pub selected_key: Option<String>,
    pub search: Entity<EditableTextState>,
    pub _search_sub: Subscription,
    pub name_editor: Option<TierlistNameEditor>,
    pub confirm_delete: bool,
    pub exporting: bool,
    pub loading_history: bool,
    pub playtimes: HashMap<String, u64>,
    pub last_played: HashMap<String, u64>,
    pub backdrop_source: Option<(String, usize)>,
    pub backdrop_blur: Option<Arc<RenderImage>>,
    pub scroll: ScrollHandle,
}

const TEST_BRANCH_SUFFIXES: &[&str] = &[
    "(game preview)",
    "game preview",
    "public test server",
    "public testing",
    "public test",
    "test server",
    "test branch",
    "unstable",
    "pts",
];

fn strip_test_branch_suffix(title: &str) -> (&str, bool) {
    let mut current = title.trim();
    let mut stripped_any = false;
    loop {
        let lower = current.to_ascii_lowercase();
        let mut next_val = None;
        for &suffix in TEST_BRANCH_SUFFIXES {
            if let Some(prefix) = lower.strip_suffix(suffix) {
                let boundary = prefix.is_empty()
                    || prefix
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_alphanumeric());
                if boundary {
                    let candidate = current[..prefix.len()].trim_end_matches(|c: char| {
                        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '·' | '|' | '/')
                    });
                    if !candidate.is_empty() {
                        next_val = Some(candidate);
                        break;
                    }
                }
            }
        }
        match next_val {
            Some(next) if next.len() < current.len() => {
                current = next;
                stripped_any = true;
            }
            _ => return (current, stripped_any),
        }
    }
}

fn tierlist_group_key(game: &raesir_backend::model::LibraryGame) -> String {
    let (clean_title, changed) = strip_test_branch_suffix(&game.title);
    if !changed {
        return raesir_backend::store_search::store_group_key(game);
    }
    let mut normalized = game.clone();
    normalized.title = clean_title.to_owned();
    raesir_backend::store_search::store_group_key(&normalized)
}

#[derive(Clone)]
struct TierDrag {
    game_key: String,
    title: SharedString,
    poster: Option<Arc<RenderImage>>,
}

struct TierDragPreview {
    title: SharedString,
    poster: Option<Arc<RenderImage>>,
}

impl Render for TierDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(rems(8.5))
            .h(rems(12.75))
            .rounded(rems(0.8))
            .overflow_hidden()
            .bg(rgb(0x141414))
            .shadow(theme::floating_shadow())
            .opacity(0.94)
            .child(match &self.poster {
                Some(image) => img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(rems(0.8))
                    .into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(rems(0.6))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_center()
                            .whitespace_normal()
                            .line_clamp(3)
                            .text_ellipsis()
                            .text_size(rems(CARD_TITLE_FONT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT_HI))
                            .child(self.title.clone()),
                    )
                    .into_any_element(),
            })
    }
}

struct TierPalette {
    accent: u32,
    wash: u32,
    badge_bg: u32,
    fg: u32,
}

fn tier_palette(tier: &str) -> TierPalette {
    match tier {
        "S" => TierPalette {
            accent: 0xe67c84,
            wash: 0xe67c8422,
            badge_bg: 0xe67c8438,
            fg: 0xffc2c7,
        },
        "A" => TierPalette {
            accent: 0xe69f6e,
            wash: 0xe69f6e22,
            badge_bg: 0xe69f6e38,
            fg: 0xffd9be,
        },
        "B" => TierPalette {
            accent: 0xe6cc6e,
            wash: 0xe6cc6e20,
            badge_bg: 0xe6cc6e34,
            fg: 0xfff0b8,
        },
        "C" => TierPalette {
            accent: 0x6ed49a,
            wash: 0x6ed49a20,
            badge_bg: 0x6ed49a34,
            fg: 0xbaf5d3,
        },
        "D" => TierPalette {
            accent: 0x78a9f0,
            wash: 0x78a9f022,
            badge_bg: 0x78a9f038,
            fg: 0xc4ddff,
        },
        _ => TierPalette {
            accent: 0xbac8c1,
            wash: 0xffffff14,
            badge_bg: 0xffffff18,
            fg: 0xdce6e1,
        },
    }
}

fn tier_color(tier: &str) -> (u32, u32) {
    let p = tier_palette(tier);
    (p.badge_bg, p.fg)
}

fn tier_poster_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0x00000080).into(),
            offset: point(px(0.), px(12.)),
            blur_radius: px(28.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x00000055).into(),
            offset: point(px(0.), px(4.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

pub(crate) fn status_label(status: &str) -> &'static str {
    COMPLETION_STATUSES
        .iter()
        .find(|(k, _)| *k == status)
        .map_or("Unset", |(_, l)| *l)
}

pub(crate) fn format_playtime_short(minutes: u64) -> String {
    if minutes == 0 {
        "—".into()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else {
        format!("{:.1}h", minutes as f64 / 60.0)
    }
}

impl Launcher {
    pub(crate) fn toggle_view_mode(&mut self, cx: &mut Context<Self>) {
        self.view_mode = match self.view_mode {
            LibraryViewMode::Grid => LibraryViewMode::List,
            LibraryViewMode::List => {
                self.selected_keys.clear();
                LibraryViewMode::Grid
            }
        };
        self.reset_rows();
        cx.notify();
    }

    pub(crate) fn cycle_sort(&mut self, sort: LibrarySort, cx: &mut Context<Self>) {
        self.library_sort = sort;
        self.update_visible_matches();
        cx.notify();
    }

    pub(crate) fn sync_steam_collections_now(&mut self, cx: &mut Context<Self>) {
        if self.steam_collections_syncing {
            return;
        }
        self.steam_collections_syncing = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sync_steam_collections() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.steam_collections_syncing = false;
                match result {
                    Ok((personal, report)) => {
                        this.personal_games = personal;
                        this.filter(cx);
                        let restart_hint = if report.steam_running && report.pushed_collections > 0
                        {
                            " (restart Steam to apply pushed changes)"
                        } else {
                            ""
                        };
                        this.notice(
                            format!(
                                "Steam collections synced · {} imported, {} pushed{restart_hint}",
                                report.imported_games, report.pushed_collections
                            ),
                            cx,
                        );
                    }
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn mutate_personal_game(
        &mut self,
        key: &str,
        mutate: impl FnOnce(&mut raesir_backend::sync::merge::PersonalGame) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self
            .games
            .iter()
            .find(|g| g.source.key == key)
            .map(|g| g.source.clone())
        else {
            return;
        };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.update_personal_game(&game, mutate) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(personal) => {
                        this.personal_games = personal;
                        this.filter(cx);
                    }
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn mutate_selected_bulk(
        &mut self,
        mutate: impl Fn(&mut raesir_backend::sync::merge::PersonalGame) + Send + Sync + 'static,
        clear_selection: bool,
        notice: String,
        cx: &mut Context<Self>,
    ) {
        let games: Vec<raesir_backend::model::LibraryGame> = self
            .games
            .iter()
            .filter(|g| self.selected_keys.contains(g.source.key.as_str()))
            .map(|g| g.source.clone())
            .collect();
        if games.is_empty() {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let refs: Vec<&raesir_backend::model::LibraryGame> = games.iter().collect();
                    backend.update_personal_bulk(&refs, mutate)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(personal) => {
                        this.personal_games = personal;
                        if clear_selection {
                            this.selected_keys.clear();
                        }
                        this.filter(cx);
                        this.notice(notice, cx);
                    }
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_quick_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let focus = query.focus_handle(cx);
        let sub = cx.observe(&query, |this, _, cx| {
            if let Some(q) = &mut this.quick_launch {
                q.selected = 0;
            }
            cx.notify();
        });
        self.quick_launch = Some(QuickLaunchState {
            query,
            selected: 0,
            _sub: sub,
        });
        self.menu = false;
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close_quick_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_launch.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn quick_launch_matches(&self, cx: &App) -> Vec<usize> {
        let Some(state) = &self.quick_launch else {
            return Vec::new();
        };
        let q = state.query.read(cx).as_str().trim().to_owned();
        let mut scored: Vec<(u16, bool, usize)> = self
            .games
            .iter()
            .enumerate()
            .filter_map(|(idx, g)| {
                let pg = self.personal_games.get(g.source.key.as_str());
                if pg.is_some_and(|p| p.hidden) {
                    return None;
                }
                let score = if q.is_empty() {
                    let recent = g
                        .source
                        .steam_play_history
                        .and_then(|h| h.last_played)
                        .unwrap_or(0);
                    let fav = u16::from(pg.is_some_and(|p| p.favourite)) * 100;
                    fav + if recent > 0 { 50 } else { 0 }
                } else {
                    fuzzy_match_score(g, &q, pg)?
                };
                let installed = g.installed(1, self.host) == 1;
                Some((score, installed, idx))
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| self.games[a.2].title.cmp(&self.games[b.2].title))
        });
        scored.into_iter().take(10).map(|(_, _, i)| i).collect()
    }

    pub(crate) fn handle_quick_launch_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.quick_launch.is_none() {
            return false;
        }
        let matches = self.quick_launch_matches(cx);
        match key.key.as_str() {
            "escape" => {
                self.close_quick_launch(window, cx);
                true
            }
            "down" => {
                if let Some(q) = &mut self.quick_launch
                    && !matches.is_empty()
                {
                    q.selected = (q.selected + 1) % matches.len();
                    cx.notify();
                }
                true
            }
            "up" => {
                if let Some(q) = &mut self.quick_launch
                    && !matches.is_empty()
                {
                    q.selected = (q.selected + matches.len() - 1) % matches.len();
                    cx.notify();
                }
                true
            }
            "enter" => {
                let sel = self.quick_launch.as_ref().map_or(0, |q| q.selected);
                if let Some(&idx) = matches.get(sel) {
                    let g = &self.games[idx];
                    let key_str = g.source.key.clone();
                    let can_play = g.installed(1, self.host) == 1 && g.source.launch.is_some();
                    self.close_quick_launch(window, cx);
                    if can_play && !key.modifiers.shift {
                        self.action(key_str, "launch", cx);
                    } else {
                        self.open_details(&key_str, cx);
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub(crate) fn quick_launch_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.quick_launch else {
            return div().into_any_element();
        };
        let matches = self.quick_launch_matches(cx);
        let selected = state.selected.min(matches.len().saturating_sub(1));
        let query_entity = state.query.clone();

        modal(38., |box_div| {
            box_div
                .gap(rems(0.75))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.3))
                                .child("Quick Launch"),
                        )
                        .child(
                            div()
                                .text_size(rems(CARD_TITLE_FONT_SIZE))
                                .text_color(rgb(theme::TEXT_DIM))
                                .child("Enter to play · Shift+Enter details"),
                        ),
                )
                .child(
                    input_container().child(
                        text_input("quick-launch-input")
                            .state(query_entity.downgrade())
                            .placeholder("Type title, abbreviation (gtav, cp2077), tag…")
                            .placeholder_color(rgb(theme::TEXT_DIM))
                            .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                            .flex_1()
                            .min_w_0()
                            .text_size(rems(CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_HI)),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.35))
                        .when(matches.is_empty(), |d| {
                            d.child(
                                div()
                                    .py(rems(1.))
                                    .text_center()
                                    .text_color(rgb(theme::TEXT_DIM))
                                    .child("No matching games"),
                            )
                        })
                        .children(matches.into_iter().enumerate().map(|(row_i, game_idx)| {
                            let g = &self.games[game_idx];
                            let is_sel = row_i == selected;
                            let installed = g.installed(1, self.host) == 1;
                            let can_play = installed && g.source.launch.is_some();
                            let key_play = g.source.key.clone();
                            let key_open = g.source.key.clone();
                            let store_icon = STORES[g.store];
                            let playtime = g
                                .source
                                .steam_play_history
                                .and_then(|h| h.minutes_played)
                                .unwrap_or(0);
                            div()
                                .id(("ql-row", row_i))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.65))
                                .px(rems(0.75))
                                .py(rems(0.5))
                                .rounded(rems(0.75))
                                .cursor_pointer()
                                .bg(if is_sel {
                                    rgba(0xffffff24)
                                } else {
                                    rgba(0xffffff0a)
                                })
                                .hover(|s| s.bg(rgba(0xffffff20)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.close_quick_launch(window, cx);
                                    if can_play {
                                        this.action(key_play.clone(), "launch", cx);
                                    } else {
                                        this.open_details(&key_play, cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.6))
                                        .child(icon(store_icon).size(rems(1.25)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(if is_sel {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .child(g.title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(rems(0.5))
                                        .when(playtime > 0, |d| {
                                            d.child(
                                                div()
                                                    .text_color(rgb(theme::TEXT_DIM))
                                                    .child(format_playtime_short(playtime)),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px(rems(0.55))
                                                .py(rems(0.15))
                                                .rounded_full()
                                                .bg(if can_play {
                                                    rgba(0x4ade8024)
                                                } else {
                                                    rgba(0xffffff14)
                                                })
                                                .text_color(if can_play {
                                                    rgb(0x9ff4bc)
                                                } else {
                                                    rgb(theme::TEXT_MID)
                                                })
                                                .child(if can_play { "Play" } else { "Details" }),
                                        )
                                        .child(
                                            text_button(("ql-details", row_i), "Info")
                                                .bg(rgba(0xffffff12))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.close_quick_launch(window, cx);
                                                        this.open_details(&key_open, cx);
                                                        cx.stop_propagation();
                                                    },
                                                )),
                                        ),
                                )
                        })),
                )
        })
        .into_any_element()
    }

    pub(crate) fn open_what_to_play(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        let mut state = WhatToPlayState::default();
        state.picked_key = self.pick_random_game_key(&state);
        self.what_to_play = Some(state);
        cx.notify();
    }

    fn update_what_to_play(
        &mut self,
        mutate: impl FnOnce(&mut WhatToPlayState),
        cx: &mut Context<Self>,
    ) {
        let Some(mut state) = self.what_to_play.take() else {
            return;
        };
        mutate(&mut state);
        state.seed = state.seed.wrapping_add(7919);
        state.picked_key = self.pick_random_game_key(&state);
        self.what_to_play = Some(state);
        cx.notify();
    }

    pub(crate) fn pick_random_game_key(&self, state: &WhatToPlayState) -> Option<String> {
        let candidates: Vec<&crate::Game> = self
            .games
            .iter()
            .filter(|g| {
                let pg = self.personal_games.get(g.source.key.as_str());
                if pg.is_some_and(|p| p.hidden) {
                    return false;
                }
                if state.installed_only && g.installed(1, self.host) != 1 {
                    return false;
                }
                if state.unfinished_only
                    && pg.and_then(|p| p.status.as_deref()) == Some("completed")
                {
                    return false;
                }
                if state.backlog_only && pg.and_then(|p| p.status.as_deref()) != Some("backlog") {
                    return false;
                }
                if let Some(max_h) = state.max_hours {
                    let hltb = self
                        .backend
                        .cached_hltb(&g.source)
                        .flatten()
                        .filter(|e| e.main_story > 0.0)
                        .map(|e| e.main_story as f32);
                    if hltb.is_none_or(|h| h <= 0.0 || h > max_h) {
                        return false;
                    }
                }
                true
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let mut x = state.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        x ^= x >> 33;
        let idx = (x as usize) % candidates.len();
        Some(candidates[idx].source.key.clone())
    }

    pub(crate) fn what_to_play_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.what_to_play else {
            return div().into_any_element();
        };
        let installed_only = state.installed_only;
        let unfinished_only = state.unfinished_only;
        let backlog_only = state.backlog_only;
        let max_hours = state.max_hours;
        let picked = state
            .picked_key
            .as_deref()
            .and_then(|k| self.games.iter().find(|g| g.source.key == k));

        modal(36., |box_div| {
            box_div
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.35))
                                .child("What to play?"),
                        )
                        .child(
                            icon_button("wtp-close", "close", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.what_to_play = None;
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.45))
                        .child(
                            choice_chip("wtp-installed", "Installed only", installed_only)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_what_to_play(
                                        |s| s.installed_only = !s.installed_only,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            choice_chip("wtp-unfinished", "Not completed", unfinished_only)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_what_to_play(
                                        |s| s.unfinished_only = !s.unfinished_only,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            choice_chip("wtp-backlog", "Backlog only", backlog_only).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.update_what_to_play(
                                        |s| s.backlog_only = !s.backlog_only,
                                        cx,
                                    );
                                }),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(rems(0.45))
                        .child(div().text_color(rgb(theme::TEXT_DIM)).child("HLTB max:"))
                        .children(
                            [
                                (None, "Any"),
                                (Some(5.0), "≤ 5h"),
                                (Some(10.0), "≤ 10h"),
                                (Some(25.0), "≤ 25h"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (limit, label))| {
                                choice_chip(("wtp-hours", idx), label, max_hours == limit)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_what_to_play(|s| s.max_hours = limit, cx);
                                    }))
                            }),
                        ),
                )
                .child(if let Some(g) = picked {
                    let poster = g.card_poster.clone().or_else(|| g.poster.clone());
                    let hltb = self
                        .backend
                        .cached_hltb(&g.source)
                        .flatten()
                        .filter(|e| e.main_story > 0.0)
                        .map(|e| e.main_story as f32);
                    let playtime = g
                        .source
                        .steam_play_history
                        .and_then(|h| h.minutes_played)
                        .unwrap_or(0);
                    let pg = self.personal_games.get(g.source.key.as_str());
                    let can_play = g.installed(1, self.host) == 1 && g.source.launch.is_some();
                    let key_play = g.source.key.clone();
                    let key_open = g.source.key.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(1.))
                        .p(rems(0.9))
                        .rounded(rems(1.))
                        .bg(rgba(0xffffff0f))
                        .child(
                            div()
                                .w(rems(5.5))
                                .h(rems(8.2))
                                .flex_none()
                                .rounded(rems(0.7))
                                .overflow_hidden()
                                .bg(rgba(0x101010b3))
                                .when_some(poster, |d, img_arc| {
                                    d.child(img(img_arc).size_full().object_fit(ObjectFit::Cover))
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(rems(0.45))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(rems(1.35))
                                        .child(g.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(theme::TEXT_MID))
                                        .child(format!(
                                            "{} · Played {}",
                                            STORE_NAMES[g.store],
                                            format_playtime_short(playtime)
                                        )),
                                )
                                .when_some(hltb, |d, h| {
                                    d.child(
                                        div()
                                            .text_color(rgb(theme::TEXT_DIM))
                                            .child(format!("HLTB Main: ~{h:.1}h")),
                                    )
                                })
                                .when_some(pg.and_then(|p| p.status.as_deref()), |d, st| {
                                    d.child(
                                        div()
                                            .text_color(rgb(0x9ff4bc))
                                            .child(format!("Status: {}", status_label(st))),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(rems(0.45))
                                        .pt(rems(0.35))
                                        .when(can_play, |d| {
                                            d.child(
                                                text_button("wtp-play", "Play")
                                                    .bg(rgba(0xdcece4f2))
                                                    .text_color(rgb(0x181c1a))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.what_to_play = None;
                                                        this.action(key_play.clone(), "launch", cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            text_button("wtp-open", "Details")
                                                .bg(rgba(0xffffff1a))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.what_to_play = None;
                                                    this.open_details(&key_open, cx);
                                                })),
                                        )
                                        .child(
                                            text_button("wtp-reroll", "Reroll")
                                                .bg(rgba(0xffffff12))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.update_what_to_play(|_| {}, cx);
                                                })),
                                        ),
                                ),
                        )
                } else {
                    div()
                        .p(rems(1.2))
                        .rounded(rems(0.9))
                        .bg(rgba(0xffffff0a))
                        .text_center()
                        .text_color(rgb(theme::TEXT_DIM))
                        .child("No games match these filters. Relax a filter or open game details to cache HLTB times.")
                })
        })
        .into_any_element()
    }

    pub(crate) fn what_to_play_artwork_index(&self) -> Option<usize> {
        let key = self.what_to_play.as_ref()?.picked_key.as_deref()?;
        self.games.iter().position(|g| g.source.key == key)
    }

    pub(crate) fn open_tierlist(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.filters_open = false;
        self.custom_tierlists = self.backend.tierlists();
        let search = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let search_sub = cx.observe(&search, |_, _, cx| cx.notify());
        self.tierlist = Some(TierlistState {
            active_id: DEFAULT_TIERLIST_ID.into(),
            selected_key: None,
            search,
            _search_sub: search_sub,
            name_editor: None,
            confirm_delete: false,
            exporting: false,
            loading_history: true,
            playtimes: HashMap::new(),
            last_played: HashMap::new(),
            backdrop_source: None,
            backdrop_blur: None,
            scroll: ScrollHandle::new(),
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let b1 = backend.clone();
            let (playtimes, last_played) = cx
                .background_executor()
                .spawn(async move { b1.played_history_by_game() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.tierlist {
                    state.playtimes = playtimes;
                    state.last_played = last_played;
                    cx.notify();
                }
            });
            let refreshed = cx
                .background_executor()
                .spawn(async move {
                    let count = backend.refresh_xbox_play_history();
                    (count > 0).then(|| backend.played_history_by_game())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.tierlist {
                    state.loading_history = false;
                    if let Some((playtimes, last_played)) = refreshed {
                        state.playtimes = playtimes;
                        state.last_played = last_played;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn dismiss_tierlist_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.tierlist else {
            return;
        };
        if state.name_editor.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        if state.confirm_delete {
            state.confirm_delete = false;
            cx.notify();
            return;
        }
        if state.selected_key.take().is_some() {
            cx.notify();
            return;
        }
        self.tierlist = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn handle_tierlist_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = &self.tierlist else {
            return false;
        };
        if let Some(editor) = &state.name_editor {
            let focused = editor.input.focus_handle(cx).is_focused(window);
            if focused {
                match key.key.as_str() {
                    "enter" => {
                        self.submit_tierlist_name(window, cx);
                        return true;
                    }
                    "escape" => {
                        if let Some(s) = &mut self.tierlist {
                            s.name_editor = None;
                        }
                        window.focus(&self.focus, cx);
                        cx.notify();
                        return true;
                    }
                    _ => return false,
                }
            }
        }
        if state.search.focus_handle(cx).is_focused(window) {
            if key.key == "escape" {
                window.focus(&self.focus, cx);
                cx.notify();
                return true;
            }
            return false;
        }
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return false;
        }
        let Some(sel_key) = state.selected_key.clone() else {
            return false;
        };
        let grade = match key.key.to_ascii_uppercase().as_str() {
            "S" => Some(Some("S")),
            "A" => Some(Some("A")),
            "B" => Some(Some("B")),
            "C" => Some(Some("C")),
            "D" => Some(Some("D")),
            "BACKSPACE" | "DELETE" | "0" => Some(None),
            _ => None,
        };
        if let Some(target_grade) = grade {
            self.assign_tier_in_active_tierlist(&sel_key, target_grade, cx);
            return true;
        }
        false
    }

    fn start_tierlist_name_editor(
        &mut self,
        mode: TierlistNameMode,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| EditableTextState::new(StringStorage::from(initial), cx));
        let focus = input.focus_handle(cx);
        let sub = cx.observe(&input, |_, _, cx| cx.notify());
        if let Some(state) = &mut self.tierlist {
            state.confirm_delete = false;
            state.selected_key = None;
            state.name_editor = Some(TierlistNameEditor {
                mode,
                input,
                _sub: sub,
            });
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    fn submit_tierlist_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((mode, name)) = self.tierlist.as_mut().and_then(|s| {
            let editor = s.name_editor.take()?;
            let text = editor.input.read(cx).as_str().trim().to_owned();
            Some((editor.mode, text))
        }) else {
            return;
        };
        window.focus(&self.focus, cx);
        if name.is_empty() {
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        match mode {
            TierlistNameMode::Create => {
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { backend.create_tierlist(name, true) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok((created, all)) => {
                                this.custom_tierlists = all;
                                if let Some(s) = &mut this.tierlist {
                                    s.active_id = created.id;
                                    s.selected_key = None;
                                    s.confirm_delete = false;
                                }
                            }
                            Err(err) => this.notice(err, cx),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            TierlistNameMode::Rename(id) => {
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { backend.rename_tierlist(&id, name) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok(all) => this.custom_tierlists = all,
                            Err(err) => this.notice(err, cx),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn delete_active_tierlist(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self
            .tierlist
            .as_ref()
            .map(|s| s.active_id.clone())
            .filter(|id| id != DEFAULT_TIERLIST_ID)
        else {
            return;
        };
        self.custom_tierlists.remove(&id);
        if let Some(s) = &mut self.tierlist {
            s.active_id = DEFAULT_TIERLIST_ID.into();
            s.selected_key = None;
            s.confirm_delete = false;
            s.name_editor = None;
        }
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.delete_tierlist(&id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(all) => this.custom_tierlists = all,
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn assign_tier_in_active_tierlist(
        &mut self,
        game_key: &str,
        grade: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some(active_id) = self.tierlist.as_ref().map(|s| s.active_id.clone()) else {
            return;
        };
        if let Some(s) = &mut self.tierlist {
            s.selected_key = None;
            s.confirm_delete = false;
        }
        let target_group = self
            .games
            .iter()
            .find(|g| g.source.key == game_key)
            .map(|g| tierlist_group_key(&g.source))
            .filter(|k| !k.is_empty() && k != game_key);
        let duplicate_ranked_keys: Vec<String> = target_group
            .map(|gkey| {
                self.games
                    .iter()
                    .filter(|g| {
                        g.source.key != game_key
                            && tierlist_group_key(&g.source) == gkey
                            && self.active_tier_for(&active_id, &g.source.key).is_some()
                    })
                    .map(|g| g.source.key.clone())
                    .collect()
            })
            .unwrap_or_default();

        if active_id == DEFAULT_TIERLIST_ID {
            for dup_key in duplicate_ranked_keys {
                self.mutate_personal_game(&dup_key, |pg| pg.tier = None, cx);
            }
            self.mutate_personal_game(
                game_key,
                move |pg| pg.tier = grade.map(str::to_owned),
                cx,
            );
            return;
        }
        if let Some(list) = self.custom_tierlists.get_mut(&active_id) {
            for dup_key in &duplicate_ranked_keys {
                list.entries.remove(dup_key);
            }
            match grade {
                Some(g) => {
                    list.entries.insert(game_key.to_owned(), g.to_owned());
                }
                None => {
                    list.entries.remove(game_key);
                }
            }
        }
        cx.notify();
        let backend = self.backend.clone();
        let key_owned = game_key.to_owned();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    for dup_key in duplicate_ranked_keys {
                        let _ = backend.set_tierlist_entry(&active_id, &dup_key, None);
                    }
                    backend.set_tierlist_entry(&active_id, &key_owned, grade)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(all) => this.custom_tierlists = all,
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn active_tier_for<'a>(&'a self, active_id: &str, game_key: &str) -> Option<&'a str> {
        if active_id == DEFAULT_TIERLIST_ID {
            self.personal_games
                .get(game_key)
                .and_then(|p| p.tier.as_deref())
        } else {
            self.custom_tierlists
                .get(active_id)
                .and_then(|l| l.entries.get(game_key))
                .map(String::as_str)
        }
    }

    fn game_playtime_seconds(&self, g: &crate::Game, playtimes: &HashMap<String, u64>) -> u64 {
        let steam_secs = g
            .source
            .steam_play_history
            .and_then(|h| h.minutes_played)
            .unwrap_or(0)
            .saturating_mul(60);
        let tracked = playtimes.get(g.source.key.as_str()).copied().unwrap_or(0);
        steam_secs.max(tracked)
    }

    fn game_is_played(
        &self,
        g: &crate::Game,
        playtimes: &HashMap<String, u64>,
        last_played: &HashMap<String, u64>,
    ) -> bool {
        if self.game_playtime_seconds(g, playtimes) > 0 {
            return true;
        }
        if g.source
            .steam_play_history
            .and_then(|h| h.last_played)
            .is_some_and(|ts| ts > 0)
        {
            return true;
        }
        if last_played
            .get(g.source.key.as_str())
            .is_some_and(|&ts| ts > 0)
        {
            return true;
        }
        self.personal_games.get(g.source.key.as_str()).is_some_and(|p| {
            p.tier.is_some()
                || matches!(
                    p.status.as_deref(),
                    Some("playing" | "completed" | "dropped")
                )
        })
    }

    fn tierlist_display_name(&self, id: &str) -> String {
        if let Some(list) = self.custom_tierlists.get(id)
            && !list.name.trim().is_empty()
        {
            return list.name.clone();
        }
        if id == DEFAULT_TIERLIST_ID {
            "Played".into()
        } else {
            "Tierlist".into()
        }
    }

    fn export_tierlist_png(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.tierlist.as_ref().filter(|s| !s.exporting) else {
            return;
        };
        let active_id = state.active_id.clone();
        let raw_name = self.tierlist_display_name(&active_id);
        let name = if raw_name.to_ascii_lowercase().ends_with("tierlist") {
            raw_name.clone()
        } else {
            format!("{raw_name} Tierlist")
        };
        let (by_tier, _) = self.tierlist_buckets(state, "");
        let total_ranked: usize = by_tier.iter().map(|(_, list)| list.len()).sum();
        if total_ranked == 0 {
            self.notice("Rank at least one game before exporting".into(), cx);
            return;
        }

        let lane_specs: Vec<(
            String,
            &'static str,
            Vec<(String, Option<Arc<RenderImage>>, raesir_backend::model::LibraryGame)>,
        )> = by_tier
            .into_iter()
            .map(|(grade, indices)| {
                let accent = match grade {
                    "S" => "#f87171",
                    "A" => "#fb923c",
                    "B" => "#facc15",
                    "C" => "#4ade80",
                    _ => "#60a5fa",
                };
                let items = indices
                    .into_iter()
                    .filter_map(|idx| {
                        let g = self.games.get(idx)?;
                        let img = g.poster.clone().or_else(|| g.card_poster.clone());
                        Some((g.title.clone(), img, g.source.clone()))
                    })
                    .collect();
                (grade.to_owned(), accent, items)
            })
            .collect();

        let slug: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-');
        let filename = if slug.is_empty() {
            "raesir-tierlist.png".to_owned()
        } else {
            format!("raesir-{slug}.png")
        };
        let directory = dirs::picture_dir()
            .or_else(dirs::download_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| self.backend.data.clone());

        if let Some(state) = self.tierlist.as_mut() {
            state.exporting = true;
        }
        cx.notify();

        let backend = self.backend.clone();
        let prompt = cx.prompt_for_new_path(&directory, Some(&filename));
        cx.spawn(async move |this, cx| {
            let chosen = prompt.await;
            let path = match chosen {
                Ok(Ok(Some(path))) => Some(path),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(s) = this.tierlist.as_mut() {
                            s.exporting = false;
                        }
                        this.notice(error.to_string(), cx);
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(s) = this.tierlist.as_mut() {
                            s.exporting = false;
                        }
                        this.notice(error.to_string(), cx);
                    });
                    return;
                }
            };
            let Some(mut path) = path else {
                let _ = this.update(cx, |this, cx| {
                    if let Some(s) = this.tierlist.as_mut() {
                        s.exporting = false;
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
                    let lanes = lane_specs
                        .into_iter()
                        .map(|(grade, accent_hex, items)| {
                            let items = items
                                .into_iter()
                                .map(|(title, cached_img, source)| {
                                    let render_img = cached_img
                                        .or_else(|| artwork::load_poster(&backend.cache, &source));
                                    let cover = render_img.as_deref().and_then(extract_rgba);
                                    TierlistExportItem { title, cover }
                                })
                                .collect();
                            TierlistExportLane {
                                grade,
                                accent_hex,
                                items,
                            }
                        })
                        .collect();
                    save_tierlist_png(&save_path, &TierlistExportInput { name, lanes })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = this.tierlist.as_mut() {
                    s.exporting = false;
                }
                match result {
                    Ok(()) => this.notice(format!("Saved tierlist to {}", path.display()), cx),
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tierlist_buckets(
        &self,
        state: &TierlistState,
        query: &str,
    ) -> (Vec<(&'static str, Vec<usize>)>, Vec<usize>) {
        let q = query.trim().to_lowercase();
        let active_id = state.active_id.as_str();
        let searching = !q.is_empty();

        let mut candidates: Vec<usize> = self
            .games
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                let ranked = self.active_tier_for(active_id, &g.source.key).is_some();
                let pg = self.personal_games.get(g.source.key.as_str());
                if !ranked && pg.is_some_and(|p| p.hidden) {
                    return false;
                }
                if searching {
                    return fuzzy_match_score(g, &q, pg).is_some();
                }
                if !ranked && !self.game_is_played(g, &state.playtimes, &state.last_played) {
                    return false;
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        candidates.sort_by(|&a, &b| {
            let ga = &self.games[a];
            let gb = &self.games[b];
            let ra = self.active_tier_for(active_id, &ga.source.key).is_some();
            let rb = self.active_tier_for(active_id, &gb.source.key).is_some();
            let ta = strip_test_branch_suffix(&ga.title).1;
            let tb = strip_test_branch_suffix(&gb.title).1;
            let pa = self.game_playtime_seconds(ga, &state.playtimes);
            let pb = self.game_playtime_seconds(gb, &state.playtimes);
            let ia = ga.installed(1, self.host) == 1;
            let ib = gb.installed(1, self.host) == 1;
            let oa = ga.source.in_library && !ga.source.game_pass;
            let ob = gb.source.in_library && !gb.source.game_pass;
            rb.cmp(&ra)
                .then_with(|| ta.cmp(&tb))
                .then_with(|| pb.cmp(&pa))
                .then_with(|| ib.cmp(&ia))
                .then_with(|| ob.cmp(&oa))
                .then_with(|| ga.title.cmp(&gb.title))
        });

        let mut seen_groups: HashSet<String> = HashSet::new();
        let mut by_tier: Vec<(&'static str, Vec<usize>)> =
            TIER_GRADES.iter().map(|&t| (t, Vec::new())).collect();
        let mut unranked = Vec::new();

        for idx in candidates {
            let g = &self.games[idx];
            let tier = self.active_tier_for(active_id, &g.source.key);
            let gkey = tierlist_group_key(&g.source);
            if !gkey.is_empty() && gkey != g.source.key && !seen_groups.insert(gkey) {
                continue;
            }
            if let Some(slot) = tier.and_then(|t| by_tier.iter_mut().find(|(k, _)| *k == t)) {
                slot.1.push(idx);
            } else {
                unranked.push(idx);
            }
        }
        (by_tier, unranked)
    }

    pub(crate) fn tierlist_artwork_indices(&self, cx: &App) -> Vec<usize> {
        let Some(state) = &self.tierlist else {
            return Vec::new();
        };
        let query = state.search.read(cx).as_str().to_owned();
        let (by_tier, unranked) = self.tierlist_buckets(state, &query);
        let zoom = self.zoom.max(1.);
        let content_w = (self.header_state.viewport - zoom * 4.6).max(zoom * 16.);
        let cols = ((content_w / (zoom * 9.6)).floor() as usize).max(1);
        let row_px = zoom * 13.85;
        let tiers_px: f32 = by_tier
            .iter()
            .map(|(_, list)| {
                if list.is_empty() {
                    zoom * 7.2
                } else {
                    let r = list.len().div_ceil(cols.saturating_sub(1).max(1));
                    zoom * (1.8 + r as f32 * 13.85)
                }
            })
            .sum::<f32>()
            + zoom * 7.5;
        let scroll_y = (-f32::from(state.scroll.offset().y)).max(0.);
        let unranked_scroll = (scroll_y - tiers_px).max(0.);
        let first_row = (unranked_scroll / row_px).floor() as usize;
        let visible_rows = (self.viewport_height / row_px).ceil() as usize + 2;
        let start = first_row.saturating_sub(3) * cols;
        let end = ((first_row + visible_rows + 5) * cols).min(unranked.len());

        let mut indices = Vec::new();
        for (_, list) in by_tier {
            indices.extend(list);
        }
        if start < end {
            indices.extend_from_slice(&unranked[start..end]);
        }
        indices
    }

    fn refresh_tierlist_backdrop(
        &mut self,
        by_tier: &[(&'static str, Vec<usize>)],
        unranked: &[usize],
    ) {
        let hero_idx = by_tier
            .iter()
            .flat_map(|(_, list)| list.iter().copied())
            .chain(unranked.iter().copied())
            .find(|&i| {
                self.games
                    .get(i)
                    .is_some_and(|g| g.card_poster.is_some() || g.poster.is_some())
            });
        let Some(hero_idx) = hero_idx else {
            return;
        };
        let g = &self.games[hero_idx];
        let Some(poster) = g.poster.clone().or_else(|| g.card_poster.clone()) else {
            return;
        };
        let sig = (g.source.key.clone(), poster.id.0);
        if let Some(state) = &mut self.tierlist
            && state.backdrop_source.as_ref() != Some(&sig)
        {
            state.backdrop_source = Some(sig);
            state.backdrop_blur = crate::artwork::blurred_render(&poster);
        }
    }

    pub(crate) fn tierlist_modal(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.tierlist else {
            return div().into_any_element();
        };
        let query = state.search.read(cx).as_str().to_owned();
        let (by_tier, unranked) = self.tierlist_buckets(state, &query);
        self.refresh_tierlist_backdrop(&by_tier, &unranked);

        let Some(state) = &self.tierlist else {
            return div().into_any_element();
        };
        let active_id = state.active_id.clone();
        let is_custom = active_id != DEFAULT_TIERLIST_ID;
        let selected_key = state.selected_key.clone();
        let confirm_delete = state.confirm_delete;
        let exporting = state.exporting;
        let loading_history = state.loading_history;
        let blurred_backdrop = state.backdrop_blur.clone();
        let scroll = state.scroll.clone();
        let playtimes = state.playtimes.clone();

        let mut custom_tabs: Vec<(String, String, u64)> = self
            .custom_tierlists
            .values()
            .filter(|l| l.id != DEFAULT_TIERLIST_ID)
            .map(|l| (l.id.clone(), l.name.clone(), l.created_at))
            .collect();
        custom_tabs.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.1.cmp(&b.1)));

        let default_name = self.tierlist_display_name(DEFAULT_TIERLIST_ID);
        let active_name = self.tierlist_display_name(&active_id);

        let back_pill = header::pill()
            .id("tier-back-library")
            .px(rems(1.05))
            .h(rems(header::BAR_HEIGHT))
            .gap(rems(0.5))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
            .child(icon("back").size(rems(1.15)))
            .child(
                div()
                    .text_size(rems(CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Library"),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.tierlist = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }));

        let pill_tab = |id: ElementId, label: String, active: bool| {
            div()
                .id(id)
                .px(rems(0.9))
                .py(rems(0.35))
                .rounded_full()
                .cursor_pointer()
                .text_size(rems(CARD_TITLE_FONT_SIZE))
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
                .child(label)
        };

        let tabs_pill = if let Some(editor) = &state.name_editor {
            let input_entity = editor.input.clone();
            let placeholder = match editor.mode {
                TierlistNameMode::Create => "Tierlist name…",
                TierlistNameMode::Rename(_) => "Rename tierlist…",
            };
            header::pill()
                .h(rems(header::BAR_HEIGHT))
                .pl(rems(0.95))
                .pr(rems(0.35))
                .gap(rems(0.35))
                .child(
                    div().w(rems(13.)).child(
                        text_input("tier-name-input")
                            .state(input_entity.downgrade())
                            .placeholder(placeholder)
                            .placeholder_color(rgb(theme::TEXT_DIM))
                            .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                            .selection_color(rgb_to_hsla(rgba(theme::ACCENT_HOVER)))
                            .caret_blink_interval_500ms()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_x_scroll()
                            .text_size(rems(CARD_TITLE_FONT_SIZE))
                            .line_height(rems(1.6))
                            .text_color(rgb(theme::TEXT_HI)),
                    ),
                )
                .child(
                    button_tooltip(icon_button("tier-name-save", "check", true), "Save")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_tierlist_name(window, cx);
                        })),
                )
                .child(
                    button_tooltip(icon_button("tier-name-cancel", "close", false), "Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(s) = &mut this.tierlist {
                                s.name_editor = None;
                            }
                            window.focus(&this.focus, cx);
                            cx.notify();
                        })),
                )
        } else {
            let rename_id = active_id.clone();
            let rename_initial = active_name.clone();
            header::pill()
                .h(rems(header::BAR_HEIGHT))
                .px(rems(0.35))
                .gap(rems(0.2))
                .child(
                    pill_tab(
                        "tier-tab-played".into(),
                        default_name,
                        active_id == DEFAULT_TIERLIST_ID,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.tierlist {
                            s.active_id = DEFAULT_TIERLIST_ID.into();
                            s.selected_key = None;
                            s.confirm_delete = false;
                            s.backdrop_source = None;
                        }
                        cx.notify();
                    })),
                )
                .children(custom_tabs.into_iter().enumerate().map(|(i, (id, name, _))| {
                    let tab_id = id.clone();
                    let active = active_id == id;
                    pill_tab(("tier-tab-custom", i).into(), name, active).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(s) = &mut this.tierlist {
                                s.active_id = tab_id.clone();
                                s.selected_key = None;
                                s.confirm_delete = false;
                                s.backdrop_source = None;
                            }
                            cx.notify();
                        },
                    ))
                }))
                .child(
                    button_tooltip(icon_button("tier-new", "more", false), "New tierlist")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_tierlist_name_editor(
                                TierlistNameMode::Create,
                                "",
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    button_tooltip(icon_button("tier-rename", "edit", false), "Rename tierlist")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_tierlist_name_editor(
                                TierlistNameMode::Rename(rename_id.clone()),
                                &rename_initial,
                                window,
                                cx,
                            );
                        })),
                )
                .when(is_custom, |d| {
                    d.child(if confirm_delete {
                        div()
                            .id("tier-delete-confirm")
                            .px(rems(0.85))
                            .py(rems(0.35))
                            .rounded_full()
                            .cursor_pointer()
                            .bg(rgba(theme::DANGER_SOFT))
                            .text_color(rgb(theme::DANGER))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|s| s.bg(rgba(theme::DANGER_HOVER)))
                            .child("Delete?")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.delete_active_tierlist(cx);
                            }))
                            .into_any_element()
                    } else {
                        button_tooltip(icon_button("tier-delete", "trash", false), "Delete tierlist")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(s) = &mut this.tierlist {
                                    s.confirm_delete = true;
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                })
        };

        let search_pill = header::search_field(
            "tier-search-pill",
            "tier-search-input",
            &state.search,
            header::SearchSize::Full,
            "Search any game",
            window,
            cx,
        )
        .w(rems(19.));

        let export_pill = header::pill()
            .id("tier-export-png")
            .px(rems(1.0))
            .h(rems(header::BAR_HEIGHT))
            .gap(rems(0.45))
            .when(exporting, |d| d.opacity(0.6).cursor_default())
            .when(!exporting, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.export_tierlist_png(cx);
                    }))
            })
            .child(icon("install").size(rems(1.1)))
            .child(
                div()
                    .text_size(rems(CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .child(if exporting { "Exporting…" } else { "Export PNG" }),
            );

        let top_bar = div()
            .absolute()
            .top(rems(0.7))
            .left(rems(1.1))
            .right(rems(1.1))
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(0.75))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .min_w_0()
                    .child(back_pill)
                    .child(tabs_pill),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(rems(0.6))
                    .child(search_pill)
                    .child(export_pill)
                    .when(crate::client_titlebar(window) && !self.console_mode, |d| {
                        d.child(header::window_controls(
                            cx.weak_entity(),
                            header::BUTTON_WIDTH,
                        ))
                    }),
            );

        let searching = !query.trim().is_empty();
        let unranked_count = unranked.len();
        let show_unranked = searching
            || loading_history
            || unranked_count > 0
            || by_tier.iter().any(|(_, l)| !l.is_empty());

        let selected_dock = selected_key.clone().map(|sel_key| {
            let game = self.games.iter().find(|g| g.source.key == sel_key);
            let title = game.map(|g| g.title.clone()).unwrap_or_default();
            let cur_tier = self.active_tier_for(&active_id, &sel_key).map(str::to_owned);
            div()
                .absolute()
                .bottom(rems(1.5))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    header::pill()
                        .px(rems(1.1))
                        .py(rems(0.45))
                        .gap(rems(0.65))
                        .bg(rgba(0x1b1d1fed))
                        .border_1()
                        .border_color(rgba(theme::HAIRLINE))
                        .shadow(theme::floating_shadow())
                        .child(
                            div()
                                .max_w(rems(20.))
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.25))
                                .children(TIER_GRADES.iter().enumerate().map(|(i, &grade)| {
                                    let pal = tier_palette(grade);
                                    let k = sel_key.clone();
                                    let is_cur = cur_tier.as_deref() == Some(grade);
                                    div()
                                        .id(("tier-assign", i))
                                        .w(rems(2.35))
                                        .h(rems(2.35))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(pal.fg))
                                        .bg(if is_cur {
                                            rgba(pal.badge_bg)
                                        } else {
                                            rgba(0xffffff10)
                                        })
                                        .hover(move |s| s.bg(rgba(pal.badge_bg)))
                                        .child(grade)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.assign_tier_in_active_tierlist(
                                                &k,
                                                Some(grade),
                                                cx,
                                            );
                                        }))
                                }))
                                .when(cur_tier.is_some(), |b| {
                                    let k = sel_key.clone();
                                    b.child(
                                        div()
                                            .id("tier-assign-clear")
                                            .px(rems(0.8))
                                            .h(rems(2.35))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .text_color(rgb(theme::TEXT_MID))
                                            .hover(|s| {
                                                s.bg(rgba(0xffffff1a)).text_color(rgb(theme::TEXT_HI))
                                            })
                                            .child("Remove")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.assign_tier_in_active_tierlist(&k, None, cx);
                                            })),
                                    )
                                }),
                        ),
                )
        });

        let backdrop = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(rgb(0x090c0f))
            .when_some(blurred_backdrop, |d, img_data| {
                d.child(
                    img(img_data)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x0a0d10dc), 0.),
                linear_color_stop(rgba(0x050709f6), 1.),
            )));

        div()
            .id("tierlist-fullscreen")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(s) = &mut this.tierlist {
                    let changed = s.selected_key.take().is_some() || s.confirm_delete;
                    s.confirm_delete = false;
                    if changed {
                        cx.notify();
                    }
                }
                cx.stop_propagation();
            }))
            .child(backdrop)
            .child(
                div()
                    .id("tierlist-scroll")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .pt(rems(4.5))
                    .pb(rems(5.5))
                    .px(rems(1.8))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(by_tier.into_iter().enumerate().map(|(t_idx, (grade, list))| {
                                let pal = tier_palette(grade);
                                let sel_for_row = selected_key.clone();
                                let populated = !list.is_empty();
                                div()
                                    .flex()
                                    .flex_col()
                                    .when(t_idx > 0, |d| d.child(theme::hairline()))
                                    .child(
                                        div()
                                            .id(("tier-row", t_idx))
                                            .flex()
                                            .items_center()
                                            .gap(rems(1.8))
                                            .py(rems(if populated { 0.9 } else { 0.55 }))
                                            .px(rems(0.6))
                                            .rounded(rems(0.9))
                                            .on_drag_over::<TierDrag>(move |style, _, _, _| {
                                                style.bg(linear_gradient(
                                                    90.,
                                                    linear_color_stop(rgba(pal.wash), 0.),
                                                    linear_color_stop(rgba(0x00000000), 1.),
                                                ))
                                            })
                                            .on_drop(cx.listener(
                                                move |this, drag: &TierDrag, _, cx| {
                                                    this.assign_tier_in_active_tierlist(
                                                        &drag.game_key,
                                                        Some(grade),
                                                        cx,
                                                    );
                                                },
                                            ))
                                            .when_some(sel_for_row, |d, k| {
                                                d.cursor_pointer().on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        this.assign_tier_in_active_tierlist(
                                                            &k,
                                                            Some(grade),
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    },
                                                ))
                                            })
                                            .child(
                                                div()
                                                    .w(rems(5.0))
                                                    .min_h(rems(if populated { 12.75 } else { 5.8 }))
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(1.1))
                                                    .child(
                                                        div()
                                                            .w(px(4.))
                                                            .h(rems(if populated { 4.2 } else { 2.8 }))
                                                            .rounded_full()
                                                            .bg(rgb(pal.accent)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(rems(2.75))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(rgb(pal.fg))
                                                            .child(grade),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .min_h(rems(if populated { 12.75 } else { 5.8 }))
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(rems(1.1))
                                                    .children(list.into_iter().map(|g_idx| {
                                                        self.tier_game_tile(
                                                            g_idx,
                                                            selected_key.as_deref(),
                                                            &playtimes,
                                                            cx,
                                                        )
                                                    })),
                                            ),
                                    )
                            }))
                            .when(show_unranked, |d| {
                                d.child(
                                    div()
                                        .id("tier-unranked-zone")
                                        .flex()
                                        .flex_col()
                                        .gap(rems(1.15))
                                        .mt(rems(0.8))
                                        .pt(rems(1.1))
                                        .px(rems(0.6))
                                        .pb(rems(1.5))
                                        .rounded(rems(0.9))
                                        .on_drag_over::<TierDrag>(|style, _, _, _| {
                                            style.bg(rgba(0xffffff0c))
                                        })
                                        .on_drop(cx.listener(|this, drag: &TierDrag, _, cx| {
                                            this.assign_tier_in_active_tierlist(
                                                &drag.game_key,
                                                None,
                                                cx,
                                            );
                                        }))
                                        .child(theme::hairline())
                                        .child(
                                            div()
                                                .flex()
                                                .items_baseline()
                                                .gap(rems(0.75))
                                                .child(
                                                    div()
                                                        .text_size(rems(1.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(theme::TEXT_HI))
                                                        .child(if searching {
                                                            "Results"
                                                        } else {
                                                            "Unranked"
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(rems(1.2))
                                                        .text_color(rgb(theme::TEXT_DIM))
                                                        .child(unranked_count.to_string()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(rems(1.1))
                                                .children(unranked.into_iter().map(|g_idx| {
                                                    self.tier_game_tile(
                                                        g_idx,
                                                        selected_key.as_deref(),
                                                        &playtimes,
                                                        cx,
                                                    )
                                                }))
                                                .when(loading_history && !searching, |d| {
                                                    d.child(
                                                        div()
                                                            .w(rems(8.5))
                                                            .h(rems(12.75))
                                                            .rounded(rems(0.8))
                                                            .bg(rgba(0xffffff08))
                                                            .border_1()
                                                            .border_color(rgba(0xffffff16))
                                                            .px(rems(0.9))
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap(rems(0.65))
                                                            .text_center()
                                                            .child(
                                                                icon("refresh")
                                                                    .size(rems(1.6))
                                                                    .text_color(rgb(theme::TEXT_DIM)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(rems(
                                                                        CARD_TITLE_FONT_SIZE,
                                                                    ))
                                                                    .text_color(rgb(
                                                                        theme::TEXT_DIM,
                                                                    ))
                                                                    .child("Syncing Xbox…"),
                                                            ),
                                                    )
                                                }),
                                        ),
                                )
                            }),
                    ),
            )
            .child(top_bar)
            .when_some(selected_dock, |d, dock| d.child(dock))
            .into_any_element()
    }

    fn tier_game_tile(
        &self,
        g_idx: usize,
        selected_key: Option<&str>,
        playtimes: &HashMap<String, u64>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let g = &self.games[g_idx];
        let is_sel = selected_key == Some(g.source.key.as_str());
        let poster = g.card_poster.clone().or_else(|| g.poster.clone());
        let key = g.source.key.clone();
        let secs = self.game_playtime_seconds(g, playtimes);
        let tip = if secs >= 60 {
            format!("{} · {}", g.title, format_playtime_short(secs / 60))
        } else {
            g.title.clone()
        };
        let drag_data = TierDrag {
            game_key: key.clone(),
            title: g.title.clone().into(),
            poster: poster.clone(),
        };

        let tile = div()
            .id(("tier-game", g_idx))
            .relative()
            .w(rems(8.5))
            .h(rems(12.75))
            .flex_none()
            .rounded(rems(0.8))
            .overflow_hidden()
            .cursor_grab()
            .bg(rgb(0x16181a))
            .shadow(if is_sel {
                theme::accent_glow(16.)
            } else {
                tier_poster_shadow()
            })
            .when(is_sel, |d| d.border_2().border_color(rgb(theme::ACCENT)))
            .hover(|s| s.opacity(0.92))
            .on_drag(drag_data, |drag, _, _, cx| {
                let title = drag.title.clone();
                let poster = drag.poster.clone();
                cx.new(|_| TierDragPreview { title, poster })
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(s) = &mut this.tierlist {
                    s.confirm_delete = false;
                    s.selected_key = if s.selected_key.as_deref() == Some(key.as_str()) {
                        None
                    } else {
                        Some(key.clone())
                    };
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(match poster {
                Some(img_arc) => img(img_arc)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(rems(0.8))
                    .into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(rems(0.6))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_center()
                            .whitespace_normal()
                            .line_clamp(3)
                            .text_ellipsis()
                            .text_size(rems(CARD_TITLE_FONT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT_MID))
                            .child(g.title.clone()),
                    )
                    .into_any_element(),
            });

        button_tooltip(tile, tip)
    }

    pub(crate) fn render_list_row(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let g = &self.games[i];
        let key = g.source.key.clone();
        let selected = self.selected_keys.contains(key.as_str());
        let pg = self.personal_games.get(key.as_str());
        let fav = pg.is_some_and(|p| p.favourite);
        let status = pg.and_then(|p| p.status.as_deref()).map(status_label);
        let tier = pg.and_then(|p| p.tier.clone());
        let poster = g.card_poster.clone().or_else(|| g.poster.clone());
        let store_icon = STORES[g.store];
        let playtime = g
            .source
            .steam_play_history
            .and_then(|h| h.minutes_played)
            .unwrap_or(0);
        let hltb = self
            .backend
            .cached_hltb(&g.source)
            .flatten()
            .filter(|e| e.main_story > 0.0)
            .map(|e| e.main_story as f32);
        let installed = g.installed(1, self.host) == 1;
        let can_play = installed && g.source.launch.is_some();
        let show_compat = self.show_linux_compatibility();
        let compat = self.compatibility.card_badge(g, show_compat);
        let alt_count = self.duplicate_alts.get(&i).map_or(0, Vec::len);

        let k_check = key.clone();
        let k_open = key.clone();
        let k_play = key.clone();
        let k_fav = key.clone();

        div()
            .id(("list-row", i))
            .w_full()
            .flex()
            .items_center()
            .gap(rems(0.75))
            .px(rems(0.85))
            .py(rems(0.45))
            .rounded(rems(0.8))
            .bg(if selected {
                rgba(theme::ACCENT_SOFT)
            } else {
                rgba(0xffffff0c)
            })
            .when(selected, |d| d.border_1().border_color(rgb(theme::ACCENT)))
            .hover(|s| s.bg(rgba(0xffffff18)))
            .child(
                div()
                    .id(("list-check", i))
                    .size(rems(1.65))
                    .flex_none()
                    .rounded(rems(0.4))
                    .border_1()
                    .border_color(if selected {
                        rgb(theme::ACCENT)
                    } else {
                        rgba(0xffffff40)
                    })
                    .bg(if selected {
                        rgba(theme::ACCENT_SOFT)
                    } else {
                        rgba(0x00000040)
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |d| d.child(icon("check").size(rems(1.0))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.selected_keys.remove(&k_check) {
                            this.selected_keys.insert(k_check.clone());
                        }
                        cx.notify();
                        cx.stop_propagation();
                    })),
            )
            .child(
                div()
                    .w(rems(2.3))
                    .h(rems(3.2))
                    .flex_none()
                    .rounded(rems(0.35))
                    .overflow_hidden()
                    .bg(rgba(0x101010b3))
                    .when_some(poster, |d, img_arc| {
                        d.child(img(img_arc).size_full().object_fit(ObjectFit::Cover))
                    }),
            )
            .child(
                div()
                    .id(("list-title", i))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_details(&k_open, cx);
                    }))
                    .child(icon(store_icon).size(rems(1.25)))
                    .when(alt_count > 0, |d| {
                        d.child(
                            div()
                                .px(rems(0.4))
                                .py(rems(0.08))
                                .rounded_full()
                                .bg(rgba(0xffffff18))
                                .text_color(rgb(theme::TEXT_MID))
                                .child(format!("+{alt_count}")),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if installed {
                                rgb(theme::TEXT_HI)
                            } else {
                                rgb(theme::TEXT_MID)
                            })
                            .child(g.title.clone()),
                    ),
            )
            .when_some(tier, |d, t| {
                let (bg, fg) = tier_color(&t);
                d.child(
                    div()
                        .px(rems(0.5))
                        .py(rems(0.1))
                        .rounded_full()
                        .bg(rgba(bg))
                        .text_color(rgb(fg))
                        .font_weight(FontWeight::BOLD)
                        .child(t),
                )
            })
            .when_some(status, |d, st| {
                d.child(
                    div()
                        .px(rems(0.55))
                        .py(rems(0.12))
                        .rounded_full()
                        .bg(rgba(0xffffff14))
                        .text_color(rgb(theme::TEXT_MID))
                        .child(st),
                )
            })
            .child(
                div()
                    .w(rems(5.))
                    .flex_none()
                    .text_right()
                    .text_color(rgb(theme::TEXT_MID))
                    .child(format_playtime_short(playtime)),
            )
            .child(
                div()
                    .w(rems(4.8))
                    .flex_none()
                    .text_right()
                    .text_color(rgb(theme::TEXT_DIM))
                    .child(hltb.map_or_else(|| "—".into(), |h| format!("{h:.0}h"))),
            )
            .child(
                div()
                    .w(rems(2.2))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .when_some(compat, |d, (badge, _)| d.child(badge.icon().size(rems(1.3)))),
            )
            .child(
                button_tooltip(
                    div()
                        .id(("list-fav", i))
                        .cursor_pointer()
                        .px(rems(0.35))
                        .child(icon("star").size(rems(1.25)).text_color(if fav {
                            rgb(0xf6d48b)
                        } else {
                            rgb(0x646e69)
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mutate_personal_game(&k_fav, move |pg| pg.favourite = !fav, cx);
                            cx.stop_propagation();
                        })),
                    if fav {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    },
                ),
            )
            .child(if can_play {
                text_button(("list-play", i), "Play")
                    .bg(rgba(0xdcece4e6))
                    .text_color(rgb(0x181c1a))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.action(k_play.clone(), "launch", cx);
                        cx.stop_propagation();
                    }))
                    .into_any_element()
            } else {
                div().w(rems(4.8)).flex_none().into_any_element()
            })
            .into_any_element()
    }

    pub(crate) fn bulk_action_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.selected_keys.is_empty() {
            return div().into_any_element();
        }
        let count = self.selected_keys.len();
        let uninstallable_key = self
            .games
            .iter()
            .find(|g| {
                self.selected_keys.contains(g.source.key.as_str()) && g.source.uninstall.is_some()
            })
            .map(|g| g.source.key.clone());

        div()
            .absolute()
            .bottom(rems(1.4))
            .left(rems(1.5))
            .right(rems(1.5))
            .flex()
            .justify_center()
            .child(
                theme::ink_panel()
                    .occlude()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.45))
                    .px(rems(1.))
                    .py(rems(0.6))
                    .rounded(rems(1.1))
                    .shadow(theme::dock_shadow())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .px(rems(0.35))
                            .child(format!("{count} selected")),
                    )
                    .child(
                        text_button("bulk-fav", "★ Favorite")
                            .bg(rgba(0xffffff18))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mutate_selected_bulk(
                                    |pg| pg.favourite = true,
                                    false,
                                    format!("Favorited {count} games"),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        text_button("bulk-hide", "Hide")
                            .bg(rgba(0xffffff18))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mutate_selected_bulk(
                                    |pg| pg.hidden = true,
                                    true,
                                    format!("Hid {count} games"),
                                    cx,
                                );
                            })),
                    )
                    .children(COMPLETION_STATUSES.iter().enumerate().map(|(i, &(st_key, label))| {
                        text_button(("bulk-st", i), label)
                            .bg(rgba(0xffffff14))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mutate_selected_bulk(
                                    move |pg| pg.status = Some(st_key.into()),
                                    false,
                                    format!("Marked {count} games as {label}"),
                                    cx,
                                );
                            }))
                    }))
                    .when_some(uninstallable_key, |d, first_key| {
                        d.child(
                            text_button("bulk-uninstall", "Uninstall")
                                .bg(rgba(0xff6b6b33))
                                .text_color(rgb(0xffb4b4))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm = Some(UninstallTarget::Game(first_key.clone()));
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        text_button("bulk-clear", "Clear")
                            .bg(rgba(0xffffff10))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_keys.clear();
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn select_all_visible(&mut self, cx: &mut Context<Self>) {
        if self.selected_keys.len() == self.visible.len() {
            self.selected_keys.clear();
        } else {
            self.selected_keys = self
                .visible
                .iter()
                .filter_map(|&idx| self.games.get(idx).map(|g| g.source.key.clone()))
                .collect::<HashSet<_>>();
        }
        cx.notify();
    }

    fn filter_controls(&self) -> Vec<FilterControl> {
        let mut out = Vec::new();
        if !self.header_state.active_extra_filters().is_empty() {
            out.push(FilterControl::Reset);
        }
        if self.in_discounts_mode() {
            out.push(FilterControl::Wishlist);
        }
        let visible_stores = self.backend.visible_stores();
        if visible_stores.len() > 1 {
            out.push(FilterControl::StoreAll);
            for s in visible_stores {
                out.push(FilterControl::Store(s));
            }
        }
        if self.show_linux_compatibility() {
            out.push(FilterControl::VerAll);
            for badge in crate::library::CompatibilityBadge::ALL {
                out.push(FilterControl::Ver(badge));
            }
        }
        if !self.in_store_mode() {
            if self.os == 0 {
                for i in 0..3u8 {
                    out.push(FilterControl::Status(i));
                }
            }
            if self.show_drive_filter() {
                for i in 0..4u8 {
                    out.push(FilterControl::Os(i));
                }
            }
            for s in LibrarySort::ALL {
                out.push(FilterControl::Sort(s));
            }
            out.push(FilterControl::CompletionAll);
            for &(key, _) in COMPLETION_STATUSES {
                out.push(FilterControl::Completion(key));
            }
            out.push(FilterControl::Favorites);
            out.push(FilterControl::Hidden);
            out.push(FilterControl::SyncSteam);
            let collections = raesir_backend::sync::all_collections(&self.personal_games);
            if !collections.is_empty() {
                out.push(FilterControl::CollectionAll);
                for col in collections.into_iter().take(16) {
                    out.push(FilterControl::Collection(col));
                }
            }
        }
        out
    }

    pub(crate) fn filters_item_count(&self) -> usize {
        self.filter_controls().len()
    }

    pub(crate) fn activate_filters_item(&mut self, idx: usize, cx: &mut Context<Self>) {
        let controls = self.filter_controls();
        let Some(control) = controls.get(idx).cloned() else {
            return;
        };
        match control {
            FilterControl::Reset => self.reset_extra_filters(cx),
            FilterControl::Wishlist => {
                self.personal_filters.wishlist_only = !self.personal_filters.wishlist_only;
                self.filter(cx);
            }
            FilterControl::StoreAll => {
                self.store = None;
                self.filter(cx);
            }
            FilterControl::Store(i) => {
                self.store = Some(i);
                self.filter(cx);
            }
            FilterControl::VerAll => {
                self.verification = None;
                self.filter(cx);
            }
            FilterControl::Ver(badge) => {
                self.verification = Some(badge);
                self.filter(cx);
            }
            FilterControl::Status(i) => {
                self.status = i;
                self.filter(cx);
            }
            FilterControl::Os(i) => self.select_os_filter(i, cx),
            FilterControl::Sort(s) => self.cycle_sort(s, cx),
            FilterControl::CompletionAll => {
                self.personal_filters.completion_status = None;
                self.filter(cx);
            }
            FilterControl::Completion(key) => {
                let sel = self.personal_filters.completion_status.as_deref() == Some(key);
                self.personal_filters.completion_status = if sel { None } else { Some(key.into()) };
                self.filter(cx);
            }
            FilterControl::Favorites => {
                self.personal_filters.favorites_only = !self.personal_filters.favorites_only;
                self.filter(cx);
            }
            FilterControl::Hidden => {
                self.personal_filters.show_hidden = !self.personal_filters.show_hidden;
                self.filter(cx);
            }
            FilterControl::SyncSteam => self.sync_steam_collections_now(cx),
            FilterControl::CollectionAll => {
                self.personal_filters.collection = None;
                self.filter(cx);
            }
            FilterControl::Collection(col) => {
                let sel = self.personal_filters.collection.as_deref() == Some(col.as_str());
                self.personal_filters.collection = if sel { None } else { Some(col) };
                self.filter(cx);
            }
        }
    }

    pub(crate) fn filters_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let controls = self.filter_controls();
        let focused_control = self
            .desktop_pad
            .focused_filters()
            .and_then(|idx| controls.get(idx))
            .cloned();
        let ring = |d: Stateful<Div>, target: FilterControl| {
            d.when(focused_control.as_ref() == Some(&target), |d| {
                d.border_1()
                    .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                    .bg(rgba(crate::console::glyphs::FOCUS_BG))
            })
        };
        let bounds = self.filters_bounds.get();
        let margin = self.zoom * 1.1;
        let width = (self.zoom * 29.).min((self.header_state.viewport - margin * 2.).max(0.));
        let right_edge = f32::from(bounds.origin.x + bounds.size.width);
        let left = if right_edge > 0. {
            (right_edge - width).clamp(
                margin,
                (self.header_state.viewport - width - margin).max(margin),
            )
        } else {
            (self.header_state.viewport - width - margin).max(margin)
        };
        let top = if f32::from(bounds.bottom()) > 0. {
            f32::from(bounds.bottom()) + self.zoom * 0.45
        } else {
            self.zoom * 4.05
        };

        let visible_stores = self.backend.visible_stores();
        let show_stores = visible_stores.len() > 1;
        let show_verification = self.show_linux_compatibility();
        let show_drives = self.show_drive_filter();
        let is_discounts = self.in_discounts_mode();
        let has_active = !self.header_state.active_extra_filters().is_empty();
        let collections = raesir_backend::sync::all_collections(&self.personal_games);
        let status_locked = self.os != 0;

        let section = |label: &'static str, content: Div| {
            div()
                .flex()
                .flex_col()
                .gap(rems(0.45))
                .child(
                    div()
                        .text_size(rems(CARD_TITLE_FONT_SIZE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_DIM))
                        .child(label),
                )
                .child(content)
        };

        let icon_pill = |id: ElementId, glyph: &'static str, selected: bool, tip: &'static str| {
            button_tooltip(icon_button(id, glyph, selected), tip)
        };

        let mut panel = theme::ink_panel()
            .id("filters-popover-panel")
            .occlude()
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(width))
            .max_h(px((self.viewport_height - top - margin).max(self.zoom * 10.)))
            .overflow_y_scroll()
            .rounded(rems(1.25))
            .p(rems(1.1))
            .gap(rems(0.85))
            .flex()
            .flex_col()
            .shadow(theme::dock_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(1.25))
                            .text_color(rgb(theme::TEXT_HI))
                            .child(if is_discounts {
                                "Discounts"
                            } else {
                                "Filters & Sort"
                            }),
                    )
                    .when(has_active, |d| {
                        d.child(
                            ring(
                                div()
                                    .id("filters-popover-reset")
                                    .px(rems(0.65))
                                    .py(rems(0.2))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_color(rgb(theme::ACCENT))
                                    .hover(|s| s.bg(rgba(theme::ACCENT_SOFT)))
                                    .child("Reset"),
                                FilterControl::Reset,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_extra_filters(cx);
                            })),
                        )
                    }),
            );

        if is_discounts {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        ring(
                            choice_chip(
                                "pop-wishlist-only",
                                "♥ Wishlist only",
                                self.personal_filters.wishlist_only,
                            ),
                            FilterControl::Wishlist,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.personal_filters.wishlist_only =
                                !this.personal_filters.wishlist_only;
                            this.filter(cx);
                        })),
                    ),
            );
        }

        if show_stores {
            let store_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(rems(0.25))
                .child(
                    ring(
                        icon_pill(
                            "pop-store-all".into(),
                            "all",
                            self.store.is_none(),
                            "All platforms",
                        ),
                        FilterControl::StoreAll,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store = None;
                        this.filter(cx);
                    })),
                )
                .children(visible_stores.into_iter().map(|i| {
                    ring(
                        icon_pill(
                            ("pop-store", i).into(),
                            STORES[i],
                            self.store == Some(i),
                            STORE_NAMES[i],
                        ),
                        FilterControl::Store(i),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store = Some(i);
                        this.filter(cx);
                    }))
                }));
            panel = panel.child(section("Platform", store_row));
        }

        if show_verification {
            let ver_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(rems(0.25))
                .child(
                    ring(
                        icon_pill(
                            "pop-ver-all".into(),
                            "all",
                            self.verification.is_none(),
                            "All compatibility ratings",
                        ),
                        FilterControl::VerAll,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.verification = None;
                        this.filter(cx);
                    })),
                )
                .children(crate::library::CompatibilityBadge::ALL.into_iter().enumerate().map(|(i, badge)| {
                    ring(
                        button_tooltip(
                            crate::header::button_shell(
                                ("pop-ver", i),
                                self.verification == Some(badge),
                            )
                            .hover(|s| s.bg(rgba(0xffffff29)))
                            .child(badge.icon()),
                            badge.label(),
                        ),
                        FilterControl::Ver(badge),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.verification = Some(badge);
                        this.filter(cx);
                    }))
                }));
            panel = panel.child(section("Compatibility", ver_row));
        }

        if !self.in_store_mode() {
            let install_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(rems(0.65))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.2))
                        .when(status_locked, |d| d.opacity(0.45))
                        .children(
                            [
                                ("all", "All games"),
                                ("installed", "Installed"),
                                ("not-installed", "Not installed"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (glyph, label))| {
                                let b = ring(
                                    icon_pill(
                                        ("pop-status", i).into(),
                                        glyph,
                                        self.status == i as u8,
                                        label,
                                    ),
                                    FilterControl::Status(i as u8),
                                );
                                if status_locked {
                                    b.cursor_default()
                                } else {
                                    b.on_click(cx.listener(move |this, _, _, cx| {
                                        this.status = i as u8;
                                        this.filter(cx);
                                    }))
                                }
                            }),
                        ),
                )
                .when(show_drives, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.2))
                            .pl(rems(0.5))
                            .border_l_1()
                            .border_color(rgba(theme::HAIRLINE))
                            .children(
                                [
                                    ("all", "All drives"),
                                    ("this", "Installed on this OS"),
                                    ("other", "Installed on another drive"),
                                    ("edit-copy-symbolic", "Duplicate installations"),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(i, (glyph, label))| {
                                    ring(
                                        icon_pill(
                                            ("pop-os", i).into(),
                                            glyph,
                                            self.os == i as u8,
                                            label,
                                        ),
                                        FilterControl::Os(i as u8),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_os_filter(i as u8, cx);
                                    }))
                                }),
                            ),
                    )
                });
            panel = panel
                .child(section("Install", install_row))
                .child(theme::hairline())
                .child(section(
                    "Sort by",
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.35))
                        .children(LibrarySort::ALL.into_iter().enumerate().map(|(i, s)| {
                            ring(
                                choice_chip(("pop-sort", i), s.label(), self.library_sort == s),
                                FilterControl::Sort(s),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_sort(s, cx);
                            }))
                        })),
                ))
                .child(section(
                    "Status",
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.35))
                        .child(
                            ring(
                                choice_chip(
                                    "pop-comp-all",
                                    "All",
                                    self.personal_filters.completion_status.is_none(),
                                ),
                                FilterControl::CompletionAll,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.personal_filters.completion_status = None;
                                this.filter(cx);
                            })),
                        )
                        .children(COMPLETION_STATUSES.iter().enumerate().map(
                            |(i, &(key, label))| {
                                let sel = self.personal_filters.completion_status.as_deref()
                                    == Some(key);
                                ring(
                                    choice_chip(("pop-comp", i), label, sel),
                                    FilterControl::Completion(key),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.personal_filters.completion_status = if sel {
                                        None
                                    } else {
                                        Some(key.into())
                                    };
                                    this.filter(cx);
                                }))
                            },
                        )),
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.35))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.35))
                                .child(
                                    ring(
                                        choice_chip(
                                            "pop-fav",
                                            "★ Favorites",
                                            self.personal_filters.favorites_only,
                                        ),
                                        FilterControl::Favorites,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.personal_filters.favorites_only =
                                            !this.personal_filters.favorites_only;
                                        this.filter(cx);
                                    })),
                                )
                                .child(
                                    ring(
                                        choice_chip(
                                            "pop-hidden",
                                            "Hidden",
                                            self.personal_filters.show_hidden,
                                        ),
                                        FilterControl::Hidden,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.personal_filters.show_hidden =
                                            !this.personal_filters.show_hidden;
                                        this.filter(cx);
                                    })),
                                ),
                        )
                        .child(
                            ring(
                                div()
                                    .id("pop-sync-steam")
                                    .px(rems(0.65))
                                    .py(rems(0.28))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_color(rgb(theme::ACCENT))
                                    .hover(|s| s.bg(rgba(theme::ACCENT_SOFT)))
                                    .child(if self.steam_collections_syncing {
                                        "Syncing…"
                                    } else {
                                        "Sync Steam"
                                    }),
                                FilterControl::SyncSteam,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sync_steam_collections_now(cx);
                            })),
                        ),
                );

            if !collections.is_empty() {
                let active_col = self.personal_filters.collection.clone();
                panel = panel.child(section(
                    "Collections",
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.35))
                        .child(
                            ring(
                                choice_chip("pop-col-all", "All", active_col.is_none()),
                                FilterControl::CollectionAll,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.personal_filters.collection = None;
                                this.filter(cx);
                            })),
                        )
                        .children(collections.into_iter().take(16).enumerate().map(|(i, col)| {
                            let sel = active_col.as_deref() == Some(col.as_str());
                            let c = col.clone();
                            ring(
                                choice_chip(("pop-col", i), col.clone(), sel),
                                FilterControl::Collection(col),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.personal_filters.collection =
                                    if sel { None } else { Some(c.clone()) };
                                this.filter(cx);
                            }))
                        })),
                ));
            }
        }

        div()
            .id("filters-popover-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.filters_open = false;
                    cx.notify();
                }),
            )
            .child(panel)
            .into_any_element()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FilterControl {
    Reset,
    Wishlist,
    StoreAll,
    Store(usize),
    VerAll,
    Ver(crate::library::CompatibilityBadge),
    Status(u8),
    Os(u8),
    Sort(LibrarySort),
    CompletionAll,
    Completion(&'static str),
    Favorites,
    Hidden,
    SyncSteam,
    CollectionAll,
    Collection(String),
}

#[cfg(test)]
mod tests {
    use super::{strip_test_branch_suffix, tierlist_group_key};

    #[test]
    fn tierlist_group_key_collapses_unstable_and_test_branches() {
        let mk = |store, id, title| {
            raesir_backend::catalog::entry(store, id, title, vec![], "fixture")
        };
        assert_eq!(
            tierlist_group_key(&mk("steam", "367540", "Starbound - Unstable")),
            tierlist_group_key(&mk("steam", "211820", "Starbound"))
        );
        assert_eq!(
            tierlist_group_key(&mk("epic_v2", "2", "Chivalry 2 - Public Testing")),
            tierlist_group_key(&mk("epic_v2", "1", "Chivalry 2"))
        );
        assert!(strip_test_branch_suffix("Starbound - Unstable").1);
        assert!(!strip_test_branch_suffix("Starbound").1);
    }
}
