use crate::{
    Launcher,
    header::{Tooltip, button as icon_button, button_tooltip, spinner},
    icons::icon,
    theme,
    views::{modal, text_button, text_button_base},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    game_props::{GameProperties, format_bytes, verify_url},
    game_settings::{
        CoverCandidate, CoverSource, GameOverride, LaunchBoxMatch, SteamMatch, parse_steam_app_id,
    },
    hltb::{HltbEntry, HltbOverride, SearchHit},
    model::LibraryGame,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(crate) const GAME_SETTINGS_MODAL_WIDTH: f32 = 44.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GameSettingsTab {
    General,
    Launch,
    Replay,
}

pub(crate) fn game_settings_header(
    title: String,
    store_name: String,
    close_button: Stateful<Div>,
) -> Div {
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap(rems(0.85))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(rems(0.15))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(rems(1.45))
                        .text_color(rgb(theme::TEXT_HI))
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .text_color(rgb(theme::TEXT_DIM))
                        .child(store_name),
                ),
        )
        .child(close_button)
}

pub(crate) fn game_settings_tab_bar(
    active: GameSettingsTab,
    on_general: impl Fn(&mut Launcher, &mut Window, &mut Context<Launcher>) + 'static,
    on_launch: impl Fn(&mut Launcher, &mut Window, &mut Context<Launcher>) + 'static,
    on_replay: impl Fn(&mut Launcher, &mut Window, &mut Context<Launcher>) + 'static,
    cx: &mut Context<Launcher>,
) -> Div {
    let tab = |id: &'static str, label: &'static str, selected: bool| {
        div()
            .id(id)
            .pb(rems(0.55))
            .pt(rems(0.2))
            .cursor_pointer()
            .flex()
            .flex_col()
            .items_center()
            .gap(rems(0.45))
            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if selected {
                rgb(theme::TEXT_HI)
            } else {
                rgb(theme::TEXT_DIM)
            })
            .hover(move |s| {
                s.text_color(if selected {
                    rgb(theme::TEXT_HI)
                } else {
                    rgb(theme::TEXT_MID)
                })
            })
            .child(label)
            .child(
                div()
                    .w_full()
                    .h(px(2.))
                    .rounded_full()
                    .when(selected, |d| {
                        d.bg(rgb(theme::ACCENT)).shadow(theme::accent_glow(10.))
                    }),
            )
    };

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(rems(1.6))
        .border_b_1()
        .border_color(rgba(theme::HAIRLINE))
        .child(
            tab("gs-tab-general", "General", active == GameSettingsTab::General).when(
                active != GameSettingsTab::General,
                |d| d.on_click(cx.listener(move |this, _, window, cx| on_general(this, window, cx))),
            ),
        )
        .child(
            tab("gs-tab-launch", "Launch", active == GameSettingsTab::Launch).when(
                active != GameSettingsTab::Launch,
                |d| d.on_click(cx.listener(move |this, _, window, cx| on_launch(this, window, cx))),
            ),
        )
        .child(
            tab("gs-tab-replay", "Replay", active == GameSettingsTab::Replay).when(
                active != GameSettingsTab::Replay,
                |d| d.on_click(cx.listener(move |this, _, window, cx| on_replay(this, window, cx))),
            ),
        )
}

pub(crate) struct GameSettingsState {
    pub game: LibraryGame,
    pub game_key: String,
    pub store_title: String,
    pub store_name: String,
    pub properties: Option<GameProperties>,
    pub original_steam_appid: Option<u32>,
    pub overrides: GameOverride,
    pub title_input: Entity<EditableTextState>,
    pub steam_id_input: Entity<EditableTextState>,
    pub cover_query: Entity<EditableTextState>,
    pub sgdb_key_input: Entity<EditableTextState>,
    pub hltb_query: Entity<EditableTextState>,
    pub editing_sgdb_key: bool,
    pub cover_source: Option<CoverSource>,
    pub cover_results: Vec<CoverCandidate>,
    pub cover_thumbs: HashMap<String, Arc<RenderImage>>,
    pub cover_thumbs_pending: HashSet<String>,
    pub cover_thumbs_failed: HashSet<String>,
    pub cover_loading: bool,
    pub cover_applying: bool,
    pub steam_results: Vec<SteamMatch>,
    pub steam_searching: bool,
    pub launchbox_results: Vec<LaunchBoxMatch>,
    pub launchbox_searching: bool,
    pub hltb_entry: Option<HltbEntry>,
    pub hltb_results: Vec<SearchHit>,
    pub hltb_searching: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub scroll: ScrollHandle,
    pub task: Option<Task<()>>,
}

fn section_card(title: &'static str, body: Div) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(rems(0.75))
        .py(rems(0.85))
        .child(theme::hairline())
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(rems(1.2))
                .text_color(rgb(theme::TEXT_HI))
                .child(title),
        )
        .child(body)
}

fn field_label(label: &'static str) -> Div {
    div()
        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
        .text_color(rgb(theme::TEXT_DIM))
        .child(label)
}

fn compact_input(
    id: &'static str,
    state: &Entity<EditableTextState>,
    placeholder: impl Into<SharedString>,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .min_h(rems(2.6))
        .flex()
        .items_center()
        .rounded(rems(0.55))
        .px(rems(0.8))
        .py(rems(0.45))
        .bg(rgba(theme::INK_ELEVATED))
        .border_b_1()
        .border_color(rgba(theme::INPUT_UNDERLINE))
        .child(
            text_input(id)
                .state(state.downgrade())
                .placeholder(placeholder.into())
                .placeholder_color(rgb(theme::TEXT_DIM))
                .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                .selection_color(rgb_to_hsla(rgba(theme::ACCENT_HOVER)))
                .caret_blink_interval_500ms()
                .w_full()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_x_scroll()
                .line_height(rems(1.45))
                .text_color(rgb(theme::TEXT_HI)),
        )
}

fn action_pill(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    let base = text_button_base(id, label).rounded_full();
    if primary {
        base.bg(rgba(0xdcece4f2))
            .text_color(rgb(0x202020))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.bg(rgba(0xf0f8f3ff)))
    } else {
        base.bg(rgba(theme::INK_SUBTLE))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .hover(|s| s.bg(rgba(0xffffff28)).text_color(rgb(theme::TEXT_HI)))
    }
}

pub(crate) fn store_display(store: &str) -> String {
    raesir_backend::store_search::store_display_name(store).to_owned()
}

impl Launcher {
    pub(crate) fn open_game_settings(
        &mut self,
        game_key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self
            .games
            .iter()
            .find(|g| g.source.key == game_key)
            .map(|g| g.source.clone())
            .or_else(|| {
                self.details
                    .as_ref()
                    .map(|p| p.read(cx).game().clone())
                    .filter(|g| g.key == game_key)
            })
        else {
            return;
        };
        let original = self
            .backend
            .original_game(game_key)
            .unwrap_or_else(|| game.clone());
        let overrides = self.backend.game_override(game_key);
        let original_steam_appid = (original.store == "steam")
            .then(|| original.id.parse::<u32>().ok())
            .flatten();
        let initial_title = overrides.title.clone().unwrap_or_default();
        let initial_steam_id = overrides
            .steam_app_id
            .map(|id| id.to_string())
            .unwrap_or_default();
        let effective_title = overrides
            .title
            .clone()
            .unwrap_or_else(|| original.title.clone());
        let initial_sgdb_key = self.backend.steamgriddb_api_key().unwrap_or_default();
        let hltb_entry = self.backend.cached_hltb(&game).flatten();

        let title_input = cx.new(|cx| EditableTextState::new(StringStorage::from(initial_title), cx));
        let steam_id_input =
            cx.new(|cx| EditableTextState::new(StringStorage::from(initial_steam_id), cx));
        let cover_query =
            cx.new(|cx| EditableTextState::new(StringStorage::from(effective_title.clone()), cx));
        let sgdb_key_input =
            cx.new(|cx| EditableTextState::new(StringStorage::from(initial_sgdb_key), cx));
        let hltb_query =
            cx.new(|cx| EditableTextState::new(StringStorage::from(effective_title), cx));

        self.menu = false;
        self.game_menu = None;
        self.close_downloads(cx);
        let game_for_props = game.clone();
        let props_key = game.key.clone();
        self.game_settings = Some(GameSettingsState {
            game,
            game_key: props_key.clone(),
            store_title: original.title,
            store_name: store_display(&game_for_props.store),
            properties: None,
            original_steam_appid,
            overrides,
            title_input,
            steam_id_input,
            cover_query,
            sgdb_key_input,
            hltb_query,
            editing_sgdb_key: false,
            cover_source: None,
            cover_results: Vec::new(),
            cover_thumbs: HashMap::new(),
            cover_thumbs_pending: HashSet::new(),
            cover_thumbs_failed: HashSet::new(),
            cover_loading: false,
            cover_applying: false,
            steam_results: Vec::new(),
            steam_searching: false,
            launchbox_results: Vec::new(),
            launchbox_searching: false,
            hltb_entry,
            hltb_results: Vec::new(),
            hltb_searching: false,
            saving: false,
            error: None,
            status: None,
            scroll: ScrollHandle::new(),
            task: None,
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let props = cx
                .background_executor()
                .spawn(async move { backend.game_properties(&game_for_props) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings
                    && state.game_key == props_key
                {
                    state.properties = Some(props);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        let _ = window;
        cx.notify();
    }

    pub(crate) fn close_game_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut state) = self.game_settings.take() {
            for (_, image) in state.cover_thumbs.drain() {
                let _ = window.drop_image(image);
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn current_settings_game(&self, key: &str, cx: &App) -> Option<LibraryGame> {
        self.games
            .iter()
            .find(|g| g.source.key == key)
            .map(|g| g.source.clone())
            .or_else(|| {
                self.details
                    .as_ref()
                    .map(|p| p.read(cx).game().clone())
                    .filter(|g| g.key == key)
            })
    }

    fn apply_settings_update(
        &mut self,
        game_key: &str,
        report: Option<Arc<raesir_backend::model::Report>>,
        refresh_artwork: bool,
        reload_details: bool,
        reload_hltb: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(report) = report {
            self.apply_report(report, cx);
        }
        if refresh_artwork {
            crate::artwork::refresh_game_artwork(self, game_key, cx);
        }
        if let Some(page) = &self.details
            && page.read(cx).game().key == game_key
            && let Some(updated) = self.current_settings_game(game_key, cx)
        {
            page.update(cx, |page, cx| {
                page.apply_game_settings_change(
                    updated,
                    refresh_artwork,
                    reload_details,
                    reload_hltb,
                    cx,
                );
            });
        }
    }

    fn pick_local_cover(&mut self, cx: &mut Context<Self>) {
        let Some(game_key) = self.game_settings.as_ref().map(|s| s.game_key.clone()) else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose cover image".into()),
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = paths.await;
            let chosen = match result {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => return,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error.to_string());
                        }
                        cx.notify();
                    });
                    return;
                }
                Err(_) => return,
            };
            let Some(path) = chosen else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.cover_applying = true;
                    state.error = None;
                    state.status = None;
                }
                cx.notify();
            });
            let key_for_bg = game_key.clone();
            let imported = cx
                .background_executor()
                .spawn(async move { backend.import_local_cover(&key_for_bg, &path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.cover_applying = false;
                }
                match imported {
                    Ok((overrides, report)) => {
                        if let Some(state) = &mut this.game_settings {
                            state.overrides = overrides;
                            state.cover_source = None;
                            state.status = Some("Cover updated.".into());
                            state.error = None;
                        }
                        this.apply_settings_update(&game_key, report, true, false, false, cx);
                    }
                    Err(error) => {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_remote_cover(&mut self, url: String, cx: &mut Context<Self>) {
        let Some(game_key) = self.game_settings.as_ref().map(|s| s.game_key.clone()) else {
            return;
        };
        if let Some(state) = &mut self.game_settings {
            if state.cover_applying {
                return;
            }
            state.cover_applying = true;
            state.error = None;
            state.status = None;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let key_bg = game_key.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.import_remote_cover(&key_bg, &url) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.cover_applying = false;
                }
                match result {
                    Ok((overrides, report)) => {
                        if let Some(state) = &mut this.game_settings {
                            state.overrides = overrides;
                            state.cover_source = None;
                            state.status = Some("Cover updated.".into());
                            state.error = None;
                        }
                        this.apply_settings_update(&game_key, report, true, false, false, cx);
                    }
                    Err(error) => {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        });
        if let Some(state) = &mut self.game_settings {
            state.task = Some(task);
        }
        cx.notify();
    }

    fn reset_game_cover(&mut self, cx: &mut Context<Self>) {
        let Some(game_key) = self.game_settings.as_ref().map(|s| s.game_key.clone()) else {
            return;
        };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let key_bg = game_key.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.reset_game_cover(&key_bg) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((overrides, report)) => {
                        if let Some(state) = &mut this.game_settings {
                            state.overrides = overrides;
                            state.status = Some("Cover reset to store default.".into());
                            state.error = None;
                        }
                        this.apply_settings_update(&game_key, report, true, false, false, cx);
                    }
                    Err(error) => {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_cover_search(&mut self, source: CoverSource, cx: &mut Context<Self>) {
        let Some(state) = &mut self.game_settings else {
            return;
        };
        state.cover_source = Some(source);
        state.error = None;
        state.status = None;
        if source == CoverSource::SteamGridDb && self.backend.steamgriddb_api_key().is_none() {
            state.editing_sgdb_key = true;
            state.cover_results.clear();
            state.cover_loading = false;
            cx.notify();
            return;
        }
        state.editing_sgdb_key = false;
        let query = state.cover_query.read(cx).as_str().trim().to_owned();
        let query = if query.is_empty() {
            state.store_title.clone()
        } else {
            query
        };
        let steam_app_id = state.overrides.steam_app_id.or(state.original_steam_appid);
        let launchbox_path = state.overrides.launchbox_url.clone();
        state.cover_loading = true;
        state.cover_results.clear();
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.search_covers(
                        source,
                        &query,
                        steam_app_id,
                        launchbox_path.as_deref(),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings
                    && state.cover_source == Some(source)
                {
                    state.cover_loading = false;
                    match result {
                        Ok(results) => {
                            if results.is_empty() {
                                state.status = Some(format!(
                                    "No portrait covers found on {}.",
                                    source.label()
                                ));
                            }
                            state.cover_results = results;
                        }
                        Err(error) => state.error = Some(error),
                    }
                }
                cx.notify();
            });
        });
        if let Some(state) = &mut self.game_settings {
            state.task = Some(task);
        }
        cx.notify();
    }

    fn save_sgdb_key_and_search(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self
            .game_settings
            .as_ref()
            .map(|s| s.sgdb_key_input.read(cx).as_str().trim().to_owned())
        else {
            return;
        };
        if key.is_empty() {
            if let Some(state) = &mut self.game_settings {
                state.error = Some("Enter a SteamGridDB API key first.".into());
            }
            cx.notify();
            return;
        }
        match self.backend.set_steamgriddb_api_key(Some(key)) {
            Ok(()) => self.start_cover_search(CoverSource::SteamGridDb, cx),
            Err(error) => {
                if let Some(state) = &mut self.game_settings {
                    state.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    fn request_cover_thumb(&mut self, url: &str, cx: &mut Context<Self>) {
        let Some(state) = &mut self.game_settings else {
            return;
        };
        if url.is_empty()
            || state.cover_thumbs.contains_key(url)
            || state.cover_thumbs_pending.contains(url)
            || state.cover_thumbs_failed.contains(url)
            || state.cover_thumbs_pending.len() >= 4
        {
            return;
        }
        let url = url.to_owned();
        state.cover_thumbs_pending.insert(url.clone());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let fetch_url = url.clone();
            let decoded = cx
                .background_executor()
                .spawn(async move {
                    let path = backend.detail_media(&fetch_url)?;
                    let image = image_codec::ImageReader::open(path)
                        .map_err(|e| e.to_string())?
                        .with_guessed_format()
                        .map_err(|e| e.to_string())?
                        .decode()
                        .map_err(|e| e.to_string())?
                        .thumbnail(240, 360);
                    let mut pixels = image.into_rgba8();
                    for p in pixels.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                    }
                    Ok::<_, String>(Arc::new(RenderImage::new(vec![image_codec::Frame::new(
                        pixels,
                    )])))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.cover_thumbs_pending.remove(&url);
                    match decoded {
                        Ok(image) => {
                            state.cover_thumbs.insert(url, image);
                        }
                        Err(_) => {
                            state.cover_thumbs_failed.insert(url);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn search_steam_metadata(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.game_settings else {
            return;
        };
        let typed_id = state.steam_id_input.read(cx).as_str().trim().to_owned();
        let typed_title = state.title_input.read(cx).as_str().trim().to_owned();
        let query = if !typed_id.is_empty() && parse_steam_app_id(&typed_id).is_none() {
            typed_id
        } else if !typed_title.is_empty() {
            typed_title
        } else {
            state.store_title.clone()
        };
        state.steam_searching = true;
        state.steam_results.clear();
        state.error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.search_steam_matches(&query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.steam_searching = false;
                    match result {
                        Ok(matches) => {
                            if matches.is_empty() {
                                state.status = Some("No matching Steam apps found.".into());
                            }
                            state.steam_results = matches;
                        }
                        Err(error) => state.error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn search_launchbox_metadata(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.game_settings else {
            return;
        };
        let typed_title = state.title_input.read(cx).as_str().trim().to_owned();
        let query = if !typed_title.is_empty() {
            typed_title
        } else {
            state.store_title.clone()
        };
        state.launchbox_searching = true;
        state.launchbox_results.clear();
        state.error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.search_launchbox_games(&query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.launchbox_searching = false;
                    match result {
                        Ok(matches) => {
                            if matches.is_empty() {
                                state.status = Some("No matching LaunchBox games found.".into());
                            }
                            state.launchbox_results = matches;
                        }
                        Err(error) => state.error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_metadata_overrides(&mut self, cx: &mut Context<Self>) {
        let Some((game_key, title_raw, steam_raw, launchbox_url, launchbox_title, prev)) =
            self.game_settings.as_ref().map(|s| {
                (
                    s.game_key.clone(),
                    s.title_input.read(cx).as_str().trim().to_owned(),
                    s.steam_id_input.read(cx).as_str().trim().to_owned(),
                    s.overrides.launchbox_url.clone(),
                    s.overrides.launchbox_title.clone(),
                    s.overrides.clone(),
                )
            })
        else {
            return;
        };
        let parsed_steam = if steam_raw.is_empty() {
            None
        } else if let Some(id) = parse_steam_app_id(&steam_raw) {
            Some(id)
        } else {
            if let Some(state) = &mut self.game_settings {
                state.error =
                    Some("Enter a numeric Steam App ID, a Steam store URL, or leave blank.".into());
            }
            cx.notify();
            return;
        };
        let store_title = self
            .game_settings
            .as_ref()
            .map(|s| s.store_title.clone())
            .unwrap_or_default();
        let next_title = (!title_raw.is_empty() && title_raw != store_title).then_some(title_raw);
        let title_changed = prev.title != next_title;
        let steam_changed = prev.steam_app_id != parsed_steam;
        let launchbox_changed = prev.launchbox_url != launchbox_url;
        let backend = self.backend.clone();
        if let Some(state) = &mut self.game_settings {
            state.saving = true;
            state.error = None;
        }
        cx.spawn(async move |this, cx| {
            let key_bg = game_key.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.update_game_override(&key_bg, |entry| {
                        entry.title = next_title;
                        entry.steam_app_id = parsed_steam;
                        entry.launchbox_url = launchbox_url;
                        entry.launchbox_title = launchbox_title;
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.saving = false;
                }
                match result {
                    Ok((overrides, report)) => {
                        let refresh_art = overrides.cover_path.is_none()
                            && (steam_changed || launchbox_changed);
                        if let Some(state) = &mut this.game_settings {
                            state.overrides = overrides;
                            state.steam_results.clear();
                            state.launchbox_results.clear();
                            state.status = Some("Metadata saved.".into());
                            state.error = None;
                        }
                        this.apply_settings_update(
                            &game_key,
                            report,
                            refresh_art,
                            title_changed || steam_changed,
                            title_changed,
                            cx,
                        );
                    }
                    Err(error) => {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reset_metadata_overrides(&mut self, cx: &mut Context<Self>) {
        let Some(game_key) = self.game_settings.as_ref().map(|s| s.game_key.clone()) else {
            return;
        };
        if let Some(state) = &mut self.game_settings {
            state.title_input.update(cx, |f, cx| f.emplace("", cx));
            state.steam_id_input.update(cx, |f, cx| f.emplace("", cx));
            state.overrides.launchbox_url = None;
            state.overrides.launchbox_title = None;
        }
        self.save_metadata_overrides(cx);
        let _ = game_key;
    }

    fn search_hltb_matches(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.game_settings else {
            return;
        };
        let query = state.hltb_query.read(cx).as_str().trim().to_owned();
        let query = if query.is_empty() {
            state.store_title.clone()
        } else {
            query
        };
        state.hltb_searching = true;
        state.hltb_results.clear();
        state.error = None;
        state.status = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.search_hltb(&query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.game_settings {
                    state.hltb_searching = false;
                    match result {
                        Ok(hits) => {
                            if hits.is_empty() {
                                state.status =
                                    Some("No HowLongToBeat matches found for that search.".into());
                            }
                            state.hltb_results = hits;
                        }
                        Err(error) => state.error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_hltb_choice(&mut self, hit: Option<SearchHit>, cx: &mut Context<Self>) {
        let Some(game_key) = self.game_settings.as_ref().map(|s| s.game_key.clone()) else {
            return;
        };
        let Some(game) = self.current_settings_game(&game_key, cx) else {
            return;
        };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_hltb_match(&game, hit.as_ref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((entry, overrides)) => {
                        if let Some(state) = &mut this.game_settings {
                            state.overrides = overrides;
                            state.hltb_entry = entry.clone();
                            state.hltb_results.clear();
                            state.status = Some(if entry.is_some() {
                                "HowLongToBeat match updated.".into()
                            } else {
                                "Marked as not on HowLongToBeat.".into()
                            });
                            state.error = None;
                        }
                        if let Some(page) = &this.details
                            && page.read(cx).game().key == game_key
                        {
                            page.update(cx, |page, cx| page.set_hltb_entry(entry, cx));
                        }
                    }
                    Err(error) => {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_hltb_override(&mut self, cx: &mut Context<Self>) {
        let Some(game_key) = self.game_settings.as_ref().map(|s| s.game_key.clone()) else {
            return;
        };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let key_bg = game_key.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.clear_hltb_match(&key_bg) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(overrides) => {
                        if let Some(state) = &mut this.game_settings {
                            state.overrides = overrides;
                            state.hltb_entry = None;
                            state.hltb_results.clear();
                            state.status = Some("HowLongToBeat reset to automatic matching.".into());
                            state.error = None;
                        }
                        if let Some(page) = &this.details
                            && page.read(cx).game().key == game_key
                        {
                            page.update(cx, |page, cx| page.reload_hltb(true, cx));
                        }
                    }
                    Err(error) => {
                        if let Some(state) = &mut this.game_settings {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cover_section(&mut self, cx: &mut Context<Self>) -> Div {
        let (
            game_key,
            has_custom_cover,
            cover_source,
            cover_loading,
            cover_applying,
            editing_sgdb_key,
            cover_query,
            sgdb_key_input,
            results,
            thumbs,
        ) = {
            let state = self.game_settings.as_ref().expect("game settings open");
            (
                state.game_key.clone(),
                state.overrides.cover_path.is_some(),
                state.cover_source,
                state.cover_loading,
                state.cover_applying,
                state.editing_sgdb_key,
                state.cover_query.clone(),
                state.sgdb_key_input.clone(),
                state.cover_results.clone(),
                state.cover_thumbs.clone(),
            )
        };
        for item in results.iter().take(12) {
            self.request_cover_thumb(&item.thumb_url, cx);
        }
        let current_preview = self
            .games
            .iter()
            .find(|g| g.source.key == game_key)
            .and_then(|g| g.card_poster.clone().or_else(|| g.poster.clone()));
        let has_sgdb_key = self.backend.steamgriddb_api_key().is_some();

        let body = div()
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.85))
                    .child(
                        div()
                            .w(rems(3.8))
                            .h(rems(5.7))
                            .flex_none()
                            .rounded(rems(0.55))
                            .overflow_hidden()
                            .bg(rgba(0x101010b3))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(current_preview, |d, image| {
                                d.child(img(image).size_full().object_fit(ObjectFit::Cover))
                            })
                            .when(
                                self.games
                                    .iter()
                                    .find(|g| g.source.key == game_key)
                                    .is_none_or(|g| g.card_poster.is_none() && g.poster.is_none()),
                                |d| {
                                    d.child(
                                        icon("game-buttons-symbolic")
                                            .size(rems(1.6))
                                            .text_color(rgb(0x777b7a)),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(rems(0.45))
                            .child(
                                action_pill("gs-cover-sgdb", "SteamGridDB", false)
                                    .when(!cover_applying, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.start_cover_search(CoverSource::SteamGridDb, cx);
                                        }))
                                    }),
                            )
                            .child(
                                action_pill("gs-cover-launchbox", "LaunchBox", false)
                                    .when(!cover_applying, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.start_cover_search(CoverSource::LaunchBox, cx);
                                        }))
                                    }),
                            )
                            .child(
                                action_pill("gs-cover-local", "Local file…", false)
                                    .when(!cover_applying, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.pick_local_cover(cx);
                                        }))
                                    }),
                            )
                            .when(has_custom_cover, |d| {
                                d.child(
                                    action_pill("gs-cover-reset", "Reset", false)
                                        .bg(rgba(0xff8f8f22))
                                        .when(!cover_applying, |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.reset_game_cover(cx);
                                            }))
                                        }),
                                )
                            }),
                    ),
            )
            .when_some(cover_source, |d, source| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.5))
                        .pt(rems(0.45))
                        .border_t_1()
                        .border_color(rgba(0xffffff16))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.4))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(format!("Search {}", source.label())),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.35))
                                        .when(
                                            source == CoverSource::SteamGridDb && has_sgdb_key,
                                            |d| {
                                                d.child(
                                                    action_pill("gs-sgdb-edit-key", "API key", false)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(state) =
                                                                &mut this.game_settings
                                                            {
                                                                state.editing_sgdb_key =
                                                                    !state.editing_sgdb_key;
                                                            }
                                                            cx.notify();
                                                        })),
                                                )
                                            },
                                        )
                                        .child(action_pill("gs-cover-hide", "Close", false).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(state) = &mut this.game_settings {
                                                    state.cover_source = None;
                                                    state.cover_results.clear();
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                        .when(source == CoverSource::SteamGridDb && editing_sgdb_key, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.4))
                                    .child(compact_input(
                                        "gs-sgdb-key",
                                        &sgdb_key_input,
                                        "SteamGridDB API key",
                                    ))
                                    .child(
                                        action_pill("gs-sgdb-save-key", "Save", true).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.save_sgdb_key_and_search(cx);
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .when(!(source == CoverSource::SteamGridDb && editing_sgdb_key), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.4))
                                    .child(compact_input(
                                        "gs-cover-search-input",
                                        &cover_query,
                                        "Game title",
                                    ))
                                    .child(
                                        action_pill("gs-cover-search-go", "Search", false)
                                            .when(!cover_loading, |d| {
                                                d.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.start_cover_search(source, cx);
                                                }))
                                            }),
                                    ),
                            )
                        })
                        .when(cover_loading || cover_applying, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.5))
                                    .py(rems(0.4))
                                    .text_color(rgb(0xb4c0ba))
                                    .child(spinner("gs-cover-spinner", 1.1))
                                    .child(if cover_applying {
                                        "Applying cover…"
                                    } else {
                                        "Searching covers…"
                                    }),
                            )
                        })
                        .when(!results.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(rems(0.45))
                                    .children(results.iter().take(12).enumerate().map(
                                        |(idx, candidate)| {
                                            let url = candidate.image_url.clone();
                                            let thumb = thumbs.get(&candidate.thumb_url).cloned();
                                            let dims = format!(
                                                "{}×{}",
                                                candidate.width, candidate.height
                                            );
                                            div()
                                                .id(("gs-cover-choice", idx))
                                                .w(rems(5.6))
                                                .h(rems(8.4))
                                                .relative()
                                                .rounded(rems(0.55))
                                                .overflow_hidden()
                                                .bg(rgba(0x101010b3))
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(rgba(0xffffff1a))
                                                .hover(|s| s.border_color(rgb(0xf0f8f3)))
                                                .when_some(thumb, |d, image| {
                                                    d.child(
                                                        img(image)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Cover),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .bottom(rems(0.25))
                                                        .right(rems(0.25))
                                                        .px(rems(0.3))
                                                        .py(rems(0.08))
                                                        .rounded(rems(0.3))
                                                        .bg(rgba(0x000000aa))
                                                        .text_color(rgb(0xdcece4))
                                                        .child(dims),
                                                )
                                                .when(!cover_applying, |d| {
                                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                                        this.apply_remote_cover(url.clone(), cx);
                                                    }))
                                                })
                                        },
                                    )),
                            )
                        }),
                )
            });

        section_card("Cover art", body)
    }

    fn properties_section(&self) -> Option<Div> {
        let state = self.game_settings.as_ref()?;
        let props = state.properties.as_ref();
        let folder_path = props
            .and_then(|p| p.install_path.as_deref().map(std::path::PathBuf::from))
            .or_else(|| raesir_backend::mods::local_game_folder(&state.game));
        let verify = props
            .filter(|p| p.can_verify)
            .and_then(|_| verify_url(&state.game));
        let size_bytes = props.and_then(|p| p.size_bytes);
        let build_id = props.and_then(|p| p.build_id.as_deref());
        let branch = props.and_then(|p| p.branch.as_deref());
        let cloud_status = props.and_then(|p| p.cloud_status.as_deref());
        if folder_path.is_none()
            && size_bytes.is_none()
            && build_id.is_none()
            && cloud_status.is_none()
            && verify.is_none()
        {
            return None;
        }
        let prop_row = |id: &'static str, label: &'static str, value: String| {
            let tip = value.clone();
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(1.))
                .child(div().flex_none().text_color(rgb(0xb4c0ba)).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .child(value),
                )
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
        };
        let mut body = div().flex().flex_col().gap(rems(0.45));
        if let Some(path) = folder_path {
            let display = path.to_string_lossy().into_owned();
            let tip = display.clone();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.75))
                    .child(
                        div()
                            .id("gs-prop-install-path")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(1.))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(rgb(0xb4c0ba))
                                    .child("Install location"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_right()
                                    .child(display),
                            )
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into()),
                    )
                    .child(button_tooltip(
                        div()
                            .id("gs-prop-open-folder")
                            .size(rems(2.15))
                            .flex_none()
                            .rounded_full()
                            .bg(rgba(0xffffff16))
                            .hover(|s| s.bg(rgba(0xffffff26)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("document-open-symbolic").size(rems(1.05)))
                            .on_click(move |_, _, cx| {
                                if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                                    #[cfg(windows)]
                                    cx.open_url(&path.to_string_lossy());
                                    #[cfg(not(windows))]
                                    cx.reveal_path(&path);
                                }
                            }),
                        "Open game folder",
                    )),
            );
        }
        if let Some(bytes) = size_bytes {
            body = body.child(prop_row("gs-prop-disk-size", "Size on disk", format_bytes(bytes)));
        }
        if let Some(build) = build_id {
            let branch = branch.unwrap_or("Default");
            body = body.child(prop_row(
                "gs-prop-build",
                "Build & branch",
                format!("{build} · {branch}"),
            ));
        }
        if let Some(cloud) = cloud_status {
            body = body.child(prop_row("gs-prop-cloud", "Cloud saves", cloud.to_owned()));
        }
        if let Some(url) = verify {
            body = body.child(
                div()
                    .flex()
                    .justify_end()
                    .pt(rems(0.2))
                    .child(
                        action_pill("gs-prop-verify", "Verify files", false)
                            .child(icon("check"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            );
        }
        Some(section_card("Installation", body))
    }

    fn metadata_section(&self, cx: &mut Context<Self>) -> Div {
        let state = self.game_settings.as_ref().expect("game settings open");
        let has_override = state.overrides.title.is_some()
            || state.overrides.steam_app_id.is_some()
            || state.overrides.launchbox_url.is_some();
        let steam_placeholder = state
            .original_steam_appid
            .map(|id| format!("{id} (store default)"))
            .unwrap_or_else(|| "Steam App ID or store URL".into());
        let launchbox_label = state
            .overrides
            .launchbox_title
            .clone()
            .or_else(|| state.overrides.launchbox_url.clone())
            .unwrap_or_else(|| "Automatic".into());

        let body = div()
            .flex()
            .flex_col()
            .gap(rems(0.55))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .child(field_label("Display title"))
                    .child(compact_input(
                        "gs-title-input",
                        &state.title_input,
                        state.store_title.clone(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .child(field_label("Steam metadata match"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4))
                            .child(compact_input(
                                "gs-steam-id-input",
                                &state.steam_id_input,
                                steam_placeholder,
                            ))
                            .child(
                                action_pill(
                                    "gs-steam-search",
                                    if state.steam_searching {
                                        "Searching…"
                                    } else {
                                        "Search"
                                    },
                                    false,
                                )
                                .when(!state.steam_searching, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.search_steam_metadata(cx);
                                    }))
                                }),
                            ),
                    )
                    .when(!state.steam_results.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.25))
                                .pt(rems(0.2))
                                .children(state.steam_results.iter().take(5).enumerate().map(
                                    |(idx, item)| {
                                        let id_str = item.app_id.to_string();
                                        text_button(
                                            ("gs-steam-match", idx),
                                            format!("{} · {}", item.name, item.app_id),
                                        )
                                        .w_full()
                                        .bg(rgba(0xffffff0e))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(state) = &mut this.game_settings {
                                                state
                                                    .steam_id_input
                                                    .update(cx, |f, cx| f.emplace(&id_str, cx));
                                                state.steam_results.clear();
                                            }
                                            cx.notify();
                                        }))
                                    },
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .child(field_label("LaunchBox match"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.4))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(if state.overrides.launchbox_url.is_some() {
                                        rgb(0xf0f8f3)
                                    } else {
                                        rgb(0x9fb0a7)
                                    })
                                    .child(launchbox_label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(rems(0.3))
                                    .child(
                                        action_pill(
                                            "gs-lb-search",
                                            if state.launchbox_searching {
                                                "Searching…"
                                            } else {
                                                "Search"
                                            },
                                            false,
                                        )
                                        .when(!state.launchbox_searching, |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.search_launchbox_metadata(cx);
                                            }))
                                        }),
                                    )
                                    .when(state.overrides.launchbox_url.is_some(), |d| {
                                        d.child(
                                            action_pill("gs-lb-clear", "Clear", false).on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(state) = &mut this.game_settings {
                                                        state.overrides.launchbox_url = None;
                                                        state.overrides.launchbox_title = None;
                                                    }
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                    }),
                            ),
                    )
                    .when(!state.launchbox_results.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.25))
                                .pt(rems(0.2))
                                .children(state.launchbox_results.iter().take(5).enumerate().map(
                                    |(idx, item)| {
                                        let path = item.path.clone();
                                        let title = item.title.clone();
                                        let label = match item.steam_app_id {
                                            Some(id) => format!("{} (Steam {id})", item.title),
                                            None => item.title.clone(),
                                        };
                                        text_button(("gs-lb-match", idx), label)
                                            .w_full()
                                            .bg(rgba(0xffffff0e))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(state) = &mut this.game_settings {
                                                    state.overrides.launchbox_url =
                                                        Some(path.clone());
                                                    state.overrides.launchbox_title =
                                                        Some(title.clone());
                                                    state.launchbox_results.clear();
                                                }
                                                cx.notify();
                                            }))
                                    },
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(rems(0.4))
                    .pt(rems(0.2))
                    .when(has_override, |d| {
                        d.child(action_pill("gs-meta-reset", "Reset", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.reset_metadata_overrides(cx);
                            }),
                        ))
                    })
                    .child(
                        action_pill(
                            "gs-meta-save",
                            if state.saving { "Saving…" } else { "Save metadata" },
                            true,
                        )
                        .when(!state.saving, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.save_metadata_overrides(cx);
                            }))
                        }),
                    ),
            );

        section_card("Metadata", body)
    }

    fn hltb_section(&self, cx: &mut Context<Self>) -> Div {
        let state = self.game_settings.as_ref().expect("game settings open");
        let summary = match &state.overrides.hltb {
            Some(HltbOverride::None) => "Marked as not on HowLongToBeat.".to_owned(),
            _ => match &state.hltb_entry {
                Some(entry) => {
                    let times = entry
                        .compact_label()
                        .unwrap_or_else(|| "No completion times recorded".into());
                    if entry.game_name.is_empty() {
                        times
                    } else {
                        format!("{} · {times}", entry.game_name)
                    }
                }
                None => "No HowLongToBeat match cached yet.".to_owned(),
            },
        };

        let body = div()
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .child(
                div()
                    .text_color(rgb(0xc8d8d0))
                    .whitespace_normal()
                    .child(summary),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.4))
                    .child(compact_input(
                        "gs-hltb-search-input",
                        &state.hltb_query,
                        "Search HowLongToBeat…",
                    ))
                    .child(
                        action_pill(
                            "gs-hltb-search",
                            if state.hltb_searching {
                                "Searching…"
                            } else {
                                "Search"
                            },
                            false,
                        )
                        .when(!state.hltb_searching, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.search_hltb_matches(cx);
                            }))
                        }),
                    ),
            )
            .when(!state.hltb_results.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.25))
                        .children(state.hltb_results.iter().take(6).enumerate().map(
                            |(idx, hit)| {
                                let preview = hit.to_entry(raesir_backend::hltb::MatchKind::Manual);
                                let times = preview
                                    .compact_label()
                                    .unwrap_or_else(|| "No times".into());
                                let title = match hit.release_world {
                                    Some(year) => format!("{} ({year})", hit.game_name),
                                    None => hit.game_name.clone(),
                                };
                                let chosen = hit.clone();
                                div()
                                    .id(("gs-hltb-choice", idx))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.5))
                                    .px(rems(0.65))
                                    .py(rems(0.4))
                                    .rounded(rems(0.65))
                                    .bg(rgba(0xffffff0e))
                                    .hover(|s| s.bg(rgba(0xffffff20)))
                                    .cursor_pointer()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(rgb(0xdce6e1))
                                            .child(times),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_hltb_choice(Some(chosen.clone()), cx);
                                    }))
                            },
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(rems(0.35))
                    .child(
                        action_pill("gs-hltb-none", "Not on HLTB", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.apply_hltb_choice(None, cx);
                            },
                        )),
                    )
                    .when(state.overrides.hltb.is_some(), |d| {
                        d.child(action_pill("gs-hltb-reset", "Auto match", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.clear_hltb_override(cx);
                            }),
                        ))
                    }),
            );

        section_card("HowLongToBeat", body)
    }

    pub(crate) fn game_settings_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.game_settings.is_none() {
            return div().into_any_element();
        }
        let properties_section = self.properties_section();
        let cover_section = self.cover_section(cx);
        let metadata_section = self.metadata_section(cx);
        let hltb_section = self.hltb_section(cx);
        let state = self.game_settings.as_ref().expect("game settings open");
        let title = state
            .overrides
            .title
            .clone()
            .unwrap_or_else(|| state.store_title.clone());
        let store_name = state.store_name.clone();
        let game_key = state.game_key.clone();
        let error = state.error.clone();
        let status = state.status.clone();
        let scroll = state.scroll.clone();

        let cover = self
            .games
            .iter()
            .find(|g| g.source.key == game_key)
            .and_then(|g| g.poster.clone().or_else(|| g.card_poster.clone()));

        let launch_key = game_key.clone();
        let replay_key = game_key.clone();

        modal(GAME_SETTINGS_MODAL_WIDTH, |panel| {
            panel
                .max_h(relative(0.88))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(rems(0.95))
                        .when_some(cover, |d, poster| {
                            d.child(
                                div()
                                    .w(rems(2.75))
                                    .h(rems(3.85))
                                    .flex_none()
                                    .rounded(rems(0.5))
                                    .overflow_hidden()
                                    .bg(rgba(theme::INK_ELEVATED))
                                    .child(img(poster).size_full().object_fit(ObjectFit::Cover)),
                            )
                        })
                        .child(
                            div().flex_1().min_w_0().child(game_settings_header(
                                title,
                                store_name,
                                icon_button("close-game-settings", "close", false).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_game_settings(window, cx);
                                    }),
                                ),
                            )),
                        ),
                )
                .child(game_settings_tab_bar(
                    GameSettingsTab::General,
                    |_, _, _| {},
                    move |this, window, cx| {
                        this.close_game_settings(window, cx);
                        this.open_launch_settings(launch_key.clone(), cx);
                    },
                    move |this, window, cx| {
                        let key = replay_key.clone();
                        this.close_game_settings(window, cx);
                        if let Some(game) = this
                            .games
                            .iter()
                            .find(|g| g.source.key == key)
                            .map(|g| Arc::new(g.source.clone()))
                        {
                            this.open_replay_game_settings(game, cx);
                        }
                    },
                    cx,
                ))
                .when_some(error, |d, error| {
                    d.child(
                        div()
                            .px(rems(0.85))
                            .py(rems(0.55))
                            .rounded(rems(0.7))
                            .bg(rgba(0xff6b6b2c))
                            .text_color(rgb(0xffb4b4))
                            .whitespace_normal()
                            .child(error),
                    )
                })
                .when_some(status, |d, note| {
                    d.child(
                        div()
                            .px(rems(0.85))
                            .py(rems(0.55))
                            .rounded(rems(0.7))
                            .bg(rgba(0xffffff16))
                            .text_color(rgb(0xf0f8f3))
                            .whitespace_normal()
                            .child(note),
                    )
                })
                .child(
                    div()
                        .id("game-settings-sections")
                        .w_full()
                        .max_h(rems(36.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.75))
                                .children(properties_section)
                                .child(cover_section)
                                .child(metadata_section)
                                .child(hltb_section),
                        ),
                )
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_game_settings(window, cx);
            }),
        )
        .into_any_element()
    }
}
