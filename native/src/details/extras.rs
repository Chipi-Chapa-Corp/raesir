use super::*;
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    details::{CommunityItem, CriticScore, Details, DlcItem, NewsItem, OpenCritic},
    game_props::{GameCapture, GameNotes, GameProperties, format_bytes},
    hardware::{FitVerdict, PerformanceFit},
    pcgamingwiki::PcgwSummary,
    sync::{COMPLETION_STATUSES, TIER_GRADES, merge::PersonalGame},
};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LowerTab {
    #[default]
    Reviews,
    Proton,
    News,
    Dlc,
    Community,
}

pub(super) struct ExtrasState {
    pub tab: LowerTab,
    pub properties: Option<GameProperties>,
    pub notes: Option<GameNotes>,
    pub captures: Vec<GameCapture>,
    pub capture_images: HashMap<String, Arc<RenderImage>>,
    pub capture_pending: HashSet<String>,
    pub active_capture: Option<(String, String)>,
    pub active_capture_image: Option<Arc<RenderImage>>,
    pub specs_open: bool,
    pub modal_focus: FocusHandle,
    pub note_editing: bool,
    pub note_input: Entity<EditableTextState>,
    pub note_status: Option<String>,
    pub pcgw: Option<PcgwSummary>,
    pub personal: PersonalGame,
    pub adding_collection: bool,
    pub collection_input: Entity<EditableTextState>,
    pub load_task: Option<Task<()>>,
    pub save_task: Option<Task<()>>,
}

impl ExtrasState {
    pub fn new(cx: &mut Context<DetailsPage>) -> Self {
        Self {
            tab: LowerTab::Reviews,
            properties: None,
            notes: None,
            captures: Vec::new(),
            capture_images: HashMap::new(),
            capture_pending: HashSet::new(),
            active_capture: None,
            active_capture_image: None,
            specs_open: false,
            modal_focus: cx.focus_handle(),
            note_editing: false,
            note_input: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
            note_status: None,
            pcgw: None,
            personal: PersonalGame::default(),
            adding_collection: false,
            collection_input: cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)),
            load_task: None,
            save_task: None,
        }
    }
}

pub(super) fn compact_count(count: u64) -> String {
    if count >= 1_000_000 {
        let m = count as f64 / 1_000_000.;
        if (m * 10.).round() % 10. == 0. {
            format!("{m:.0}M")
        } else {
            format!("{m:.1}M")
        }
    } else if count >= 1_000 {
        let k = count as f64 / 1_000.;
        if (k * 10.).round() % 10. == 0. {
            format!("{k:.0}k")
        } else {
            format!("{k:.1}k")
        }
    } else {
        count.to_string()
    }
}

pub(super) fn format_last_played(timestamp: u64) -> String {
    let now = raesir_backend::util::unix_now();
    let elapsed = now.saturating_sub(timestamp);
    if elapsed < 3600 {
        "Last played just now".into()
    } else if elapsed < 86_400 {
        let hours = elapsed / 3600;
        format!("Last played {hours}h ago")
    } else if elapsed < 86_400 * 14 {
        let days = elapsed / 86_400;
        format!("Last played {days}d ago")
    } else {
        let date = raesir_backend::details::display_date(&timestamp.to_string());
        if date.is_empty() {
            String::new()
        } else {
            format!("Last played {date}")
        }
    }
}

fn primary_button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(rems(0.45))
        .h(rems(2.8))
        .px(rems(1.1))
        .rounded_full()
        .cursor_pointer()
        .font_weight(FontWeight::SEMIBOLD)
        .bg(rgba(0xdcece4f2))
        .text_color(rgb(0x181c1a))
        .hover(|s| s.bg(rgba(0xf0f8f3ff)))
        .child(label)
}

fn styled_input(
    id: &'static str,
    state: &Entity<EditableTextState>,
    placeholder: &'static str,
) -> Div {
    div()
        .flex()
        .items_center()
        .w_full()
        .px(rems(0.9))
        .rounded_full()
        .bg(rgba(0x0000004d))
        .child(
            text_input(id)
                .state(state.downgrade())
                .placeholder(placeholder)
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
}

fn decode_local_image(path: &str, max_w: u32, max_h: u32) -> Option<Arc<RenderImage>> {
    let image = image_codec::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .thumbnail(max_w, max_h);
    let mut pixels = image.into_rgba8();
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image_codec::Frame::new(
        pixels,
    )])))
}

impl DetailsPage {
    pub(super) fn load_extras(&mut self, cx: &mut Context<Self>) {
        if self.mod_context.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let game = self.game.clone();
        self.extras.load_task = Some(cx.spawn(async move |this, cx| {
            let (properties, notes, captures, pcgw, personal) = cx
                .background_executor()
                .spawn(async move {
                    let properties = backend.game_properties(&game);
                    let notes = backend.game_notes(&game);
                    let captures = backend.game_captures(&game);
                    let pcgw = backend.pcgamingwiki_summary(&game).ok().flatten();
                    let personal = backend
                        .personal_games()
                        .remove(&game.key)
                        .unwrap_or_else(|| PersonalGame {
                            store: game.store.clone(),
                            id: game.id.clone(),
                            title: game.title.clone(),
                            ..Default::default()
                        });
                    (properties, notes, captures, pcgw, personal)
                })
                .await;
            this.update(cx, |this, cx| {
                if !notes.local_text.is_empty() {
                    let text = notes.local_text.clone();
                    this.extras
                        .note_input
                        .update(cx, |state, cx| state.emplace(&text, cx));
                }
                this.extras.properties = Some(properties);
                this.extras.notes = Some(notes);
                this.extras.captures = captures;
                this.extras.pcgw = pcgw;
                this.extras.personal = personal;
                this.request_capture_thumbs(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn mutate_personal(
        &mut self,
        mutate: impl FnOnce(&mut PersonalGame) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let game = self.game.clone();
        let owner = self.owner.clone();
        let key = game.key.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.update_personal_game(&game, mutate) })
                .await;
            if let Ok(map) = res {
                let updated = map.get(&key).cloned().unwrap_or_default();
                this.update(cx, |this, cx| {
                    this.extras.personal = updated;
                    cx.notify();
                })
                .ok();
                owner
                    .update(cx, |launcher, cx| {
                        launcher.personal_games = map;
                        launcher.filter(cx);
                    })
                    .ok();
            }
        })
        .detach();
    }

    pub(super) fn personal_library_panel(&self, cx: &mut Context<Self>) -> Div {
        let pg = &self.extras.personal;
        let fav = pg.favourite;
        let hidden = pg.hidden;
        let cur_status = pg.status.clone();
        let cur_tier = pg.tier.clone();
        let tags: Vec<String> = pg.tags.iter().cloned().collect();
        let adding_col = self.extras.adding_collection;

        panel()
            .gap(rems(0.7))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(rems(0.4))
                            .child(
                                crate::views::choice_chip(
                                    "details-fav-toggle",
                                    if fav { "★ Favorite" } else { "☆ Favorite" },
                                    fav,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mutate_personal(move |p| p.favourite = !fav, cx);
                                })),
                            )
                            .children(COMPLETION_STATUSES.iter().enumerate().map(
                                |(i, &(key, label))| {
                                    let active = cur_status.as_deref() == Some(key);
                                    crate::views::choice_chip(("details-status", i), label, active)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.mutate_personal(
                                                move |p| {
                                                    p.status = if active {
                                                        None
                                                    } else {
                                                        Some(key.into())
                                                    };
                                                },
                                                cx,
                                            );
                                        }))
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(rems(0.35))
                            .children(TIER_GRADES.iter().enumerate().map(|(i, &grade)| {
                                let active = cur_tier.as_deref() == Some(grade);
                                crate::views::choice_chip(("details-tier", i), grade, active)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.mutate_personal(
                                            move |p| {
                                                p.tier = if active {
                                                    None
                                                } else {
                                                    Some(grade.into())
                                                };
                                            },
                                            cx,
                                        );
                                    }))
                            }))
                            .child(
                                crate::views::choice_chip(
                                    "details-hide-toggle",
                                    if hidden { "Hidden" } else { "Hide" },
                                    hidden,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mutate_personal(move |p| p.hidden = !hidden, cx);
                                })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.4))
                    .child(muted("Collections:"))
                    .children(tags.into_iter().enumerate().map(|(i, tag)| {
                        let tag_rm = tag.clone();
                        crate::views::choice_chip(("details-tag", i), format!("{tag} ×"), true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let t = tag_rm.clone();
                                this.mutate_personal(
                                    move |p| {
                                        p.tags.remove(&t);
                                    },
                                    cx,
                                );
                            }))
                    }))
                    .when(!adding_col, |d| {
                        d.child(
                            crate::views::choice_chip("details-add-col-open", "+ Collection", false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.extras.adding_collection = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(adding_col, |d| {
                        d.child(
                            div()
                                .w(rems(14.))
                                .child(styled_input(
                                    "details-col-input",
                                    &self.extras.collection_input,
                                    "Collection name…",
                                )),
                        )
                        .child(
                            primary_button("details-col-save", "Add").on_click(cx.listener(
                                |this, _, _, cx| {
                                    let name = this
                                        .extras
                                        .collection_input
                                        .read(cx)
                                        .as_str()
                                        .trim()
                                        .to_owned();
                                    this.extras.adding_collection = false;
                                    this.extras
                                        .collection_input
                                        .update(cx, |s, cx| s.emplace("", cx));
                                    if !name.is_empty() {
                                        this.mutate_personal(
                                            move |p| {
                                                p.tags.insert(name);
                                            },
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(text_button("details-col-cancel", "Cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.extras.adding_collection = false;
                                cx.notify();
                            }),
                        ))
                    }),
            )
    }

    pub(super) fn pcgamingwiki_panel(&self, cx: &mut Context<Self>) -> Div {
        let summary = self.extras.pcgw.as_ref();
        let url = summary
            .map(|s| s.url.clone())
            .unwrap_or_else(|| raesir_backend::pcgamingwiki::direct_search_url(&self.game.title));
        let mut chips: Vec<(&'static str, String)> = Vec::new();
        if let Some(s) = summary {
            if let Some(v) = &s.ultrawide {
                chips.push(("Ultrawide", v.clone()));
            }
            if let Some(v) = &s.hdr {
                chips.push(("HDR", v.clone()));
            }
            if let Some(v) = &s.high_fps {
                chips.push(("High FPS", v.clone()));
            }
            if let Some(v) = &s.borderless {
                chips.push(("Borderless", v.clone()));
            }
            if let Some(v) = s.full_controller.as_ref().or(s.controller.as_ref()) {
                chips.push(("Controller", v.clone()));
            }
        }
        panel().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(rems(0.65))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(rems(0.5))
                        .child(heading("PCGamingWiki"))
                        .children(chips.into_iter().map(|(label, val)| {
                            let ok = val.eq_ignore_ascii_case("true")
                                || val.eq_ignore_ascii_case("native");
                            div()
                                .px(rems(0.55))
                                .py(rems(0.15))
                                .rounded_full()
                                .bg(if ok {
                                    rgba(0x4ade8022)
                                } else {
                                    rgba(0xffffff14)
                                })
                                .text_color(if ok {
                                    rgb(0x9ff4bc)
                                } else {
                                    rgb(0xdce6e1)
                                })
                                .child(format!("{label}: {val}"))
                        })),
                )
                .child(
                    text_button("open-pcgamingwiki", "Open fixes & tweaks").on_click(cx.listener(
                        move |_, _, _, _| {
                            let _ = raesir_backend::actions::open_url(&url);
                        },
                    )),
                ),
        )
    }

    fn request_capture_thumbs(&mut self, cx: &mut Context<Self>) {
        for cap in self.extras.captures.iter().take(8) {
            let source = cap.thumbnail.clone().unwrap_or_else(|| {
                if cap.video {
                    String::new()
                } else {
                    cap.path.clone()
                }
            });
            if source.is_empty()
                || self.extras.capture_images.contains_key(&source)
                || !self.extras.capture_pending.insert(source.clone())
            {
                continue;
            }
            let key = source.clone();
            cx.spawn(async move |this, cx| {
                let decoded = cx
                    .background_executor()
                    .spawn(async move { decode_local_image(&source, 480, 270) })
                    .await;
                this.update(cx, |this, cx| {
                    this.extras.capture_pending.remove(&key);
                    if let Some(image) = decoded {
                        this.extras.capture_images.insert(key, image);
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    pub(super) fn has_extra_modal_open(&self) -> bool {
        self.extras.specs_open || self.extras.active_capture.is_some() || self.live_stats.open
    }

    pub(super) fn show_notes_and_captures(&self) -> bool {
        if self.mod_context.is_some() {
            return false;
        }
        let has_notes = self
            .extras
            .notes
            .as_ref()
            .is_some_and(|n| !n.local_text.is_empty() || !n.steam_notes.is_empty());
        self.extras.note_editing || has_notes || !self.extras.captures.is_empty()
    }

    pub(super) fn open_specs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.extras.active_capture = None;
        self.extras.specs_open = true;
        window.focus(&self.extras.modal_focus, cx);
        cx.notify();
    }

    fn open_capture(&mut self, path: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.extras.specs_open = false;
        self.extras.active_capture = Some((path.clone(), title));
        self.extras.active_capture_image = self.extras.capture_images.get(&path).cloned();
        window.focus(&self.extras.modal_focus, cx);
        cx.notify();
        let target = path.clone();
        cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move { decode_local_image(&path, 1920, 1080) })
                .await;
            this.update(cx, |this, cx| {
                if this
                    .extras
                    .active_capture
                    .as_ref()
                    .is_some_and(|(p, _)| p == &target)
                    && let Some(image) = decoded
                {
                    this.extras.active_capture_image = Some(image);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn close_extra_modals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.extras.specs_open = false;
        self.extras.active_capture = None;
        self.extras.active_capture_image = None;
        self.live_stats.open = false;
        self.live_stats.task = None;
        self.live_stats.loading = false;
        window.focus(&self.return_focus, cx);
        cx.notify();
    }

    pub(super) fn install_fact_line(&self) -> Option<String> {
        let props = self.extras.properties.as_ref()?;
        let mut parts = Vec::new();
        if let Some(bytes) = props.size_bytes {
            parts.push(format_bytes(bytes));
        }
        if let Some(build) = &props.build_id {
            parts.push(format!("Build {build}"));
        }
        (!parts.is_empty()).then(|| format!("Installed: {}", parts.join(" · ")))
    }

    pub(super) fn metacritic_bubble(&self, mc: &CriticScore) -> Stateful<Div> {
        let url = mc.url.clone();
        let score = mc.score;
        let tip = format!("Metacritic {score}/100");
        bubble()
            .id("details-metacritic")
            .child(div().font_weight(FontWeight::SEMIBOLD).child(score.to_string()))
            .child(muted("Metacritic"))
            .when_some(url, |d, url| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
                    .on_click(move |_, _, cx| cx.open_url(&url))
            })
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
    }

    pub(super) fn opencritic_bubble(&self, oc: &OpenCritic) -> Stateful<Div> {
        let url = oc.url.clone();
        let score = oc.score;
        let label = if oc.tier.is_empty() {
            "OpenCritic".to_owned()
        } else {
            oc.tier.clone()
        };
        let tip = match oc.percent_recommended {
            Some(pct) => format!("OpenCritic {score}/100 · {pct}% of critics recommend"),
            None => format!("OpenCritic {score}/100"),
        };
        bubble()
            .id("details-opencritic")
            .child(div().font_weight(FontWeight::SEMIBOLD).child(score.to_string()))
            .child(muted(label))
            .when_some(url, |d, url| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
                    .on_click(move |_, _, cx| cx.open_url(&url))
            })
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
    }

    pub(super) fn online_players_bubble(
        &self,
        count: u64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = format!("{} online", compact_count(count));
        let clickable = self.resolved_steam_appid().is_some();
        let tip = if clickable {
            format!("{count} in game on Steam · click for charts")
        } else {
            format!("{count} players currently in game on Steam")
        };
        bubble()
            .id("details-online-players")
            .child(icon("eye"))
            .child(label)
            .when(clickable, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_online_stats(window, cx);
                    }))
            })
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
    }

    pub(super) fn genre_bubble(&self, data: &Details) -> Option<Stateful<Div>> {
        let (labels, extra_tags) = genre_pill_content(data);
        if labels.is_empty() {
            return None;
        }
        let pill = bubble().id("details-genres").child(labels.join(" · "));
        if extra_tags.is_empty() {
            Some(pill)
        } else {
            let tip = extra_tags.join(" · ");
            Some(pill.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into()))
        }
    }

    pub(super) fn about_metadata(&self, data: &Details) -> Option<Div> {
        let features = concise_features(data);
        if features.is_empty() && data.disclosures.is_empty() {
            return None;
        }
        let mut block = div().flex().flex_col().gap(rems(0.6));
        if !features.is_empty() {
            block = block.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.45))
                    .children(features.into_iter().map(feature_pill)),
            );
        }
        for disc in &data.disclosures {
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.45))
                    .text_color(rgb(0xe6c58d))
                    .whitespace_normal()
                    .child(icon("age").text_color(rgb(0xe6c58d)))
                    .child(format!("{}: {}", disc.kind, disc.text)),
            );
        }
        Some(block)
    }

    pub(super) fn about_footer_actions(&self, data: &Details, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(rems(0.65))
            .child(
                text_button(
                    "about-more",
                    if self.about_expanded { "Less" } else { "More" },
                )
                .child(icon(if self.about_expanded {
                    "collapse"
                } else {
                    "expand"
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.about_expanded = !this.about_expanded;
                    if !this.about_expanded {
                        this.animations.clear();
                    }
                    cx.notify();
                })),
            );

        let mut right = div().flex().flex_wrap().items_center().gap(rems(0.5));
        let mut has_right = false;
        if !data.languages.is_empty() {
            has_right = true;
            let count = data.languages.len();
            let label = if count == 1 {
                "1 language".to_owned()
            } else {
                format!("{count} languages")
            };
            right = right.child(
                text_button("details-languages-btn", label)
                    .on_click(cx.listener(|this, _, window, cx| this.open_specs(window, cx))),
            );
        }
        if !data.accessibility.is_empty() {
            has_right = true;
            let count = data.accessibility.len();
            let label = if count == 1 {
                "1 accessibility feature".to_owned()
            } else {
                format!("{count} accessibility")
            };
            right = right.child(
                text_button("details-accessibility-btn", label)
                    .on_click(cx.listener(|this, _, window, cx| this.open_specs(window, cx))),
            );
        }
        if has_right {
            row = row.child(right);
        }
        row
    }

    pub(super) fn pc_fit_header(&self, fit: Option<&PerformanceFit>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(rems(0.75))
            .child(heading("System requirements"))
            .when_some(fit, |d, fit| {
                let (icon_name, color) = match fit.verdict {
                    FitVerdict::Great => ("check", rgb(0xf0f8f3)),
                    FitVerdict::Playable => ("check", rgb(0xb5c9bf)),
                    FitVerdict::BelowMinimum => ("warning", rgb(0xe6c58d)),
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.45))
                        .text_color(color)
                        .child(icon(icon_name).text_color(color))
                        .child(fit.label.clone()),
                )
            })
    }

    pub(super) fn notes_and_captures_panel(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let notes = self.extras.notes.as_ref();
        let has_local = notes.is_some_and(|n| !n.local_text.is_empty());
        let has_captures = !self.extras.captures.is_empty();
        let editing = self.extras.note_editing;

        let mut card = panel().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.65))
                .child(heading("Notes & Captures"))
                .when(!editing, |d| {
                    d.child(
                        text_button(
                            "toggle-note-edit",
                            if has_local { "Edit" } else { "Add note" },
                        )
                        .child(icon("edit"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.extras.note_editing = true;
                            this.extras.note_status = None;
                            cx.notify();
                        })),
                    )
                }),
        );

        if editing {
            card = card
                .child(styled_input(
                    "game-note-input",
                    &self.extras.note_input,
                    "Write a note for this game…",
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.6))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.6))
                                .child(text_button("cancel-game-note", "Cancel").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.extras.note_editing = false;
                                        if let Some(saved) = &this.extras.notes {
                                            let text = saved.local_text.clone();
                                            this.extras
                                                .note_input
                                                .update(cx, |s, cx| s.emplace(&text, cx));
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .when_some(self.extras.note_status.clone(), |d, msg| {
                                    d.child(muted(msg))
                                }),
                        )
                        .child(
                            primary_button("save-game-note", "Save")
                                .on_click(cx.listener(|this, _, _, cx| this.save_note(cx))),
                        ),
                );
        } else if let Some(notes) = notes {
            if !notes.local_text.is_empty() {
                card = card.child(paragraph(notes.local_text.clone()));
            }
            for steam_note in notes.steam_notes.iter().take(2) {
                let title = if steam_note.title.is_empty() {
                    "Steam Note".to_owned()
                } else {
                    format!("Steam Note · {}", steam_note.title)
                };
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.25))
                        .p(rems(0.85))
                        .rounded(rems(0.9))
                        .bg(rgba(0x10101080))
                        .child(muted(title))
                        .when(!steam_note.content.is_empty(), |d| {
                            d.child(paragraph(steam_note.content.clone()))
                        }),
                );
            }
        }

        if has_captures {
            let thumb_w = if compact { 9.8 } else { 11. };
            let thumb_h = if compact { 5.6 } else { 6.2 };
            let strip = div()
                .flex()
                .flex_wrap()
                .gap(rems(0.65))
                .children(self.extras.captures.iter().take(6).enumerate().map(
                    |(idx, cap)| {
                        let source = cap.thumbnail.clone().unwrap_or_else(|| cap.path.clone());
                        let image = self.extras.capture_images.get(&source).cloned();
                        let open_path = cap.path.clone();
                        let label = cap.title.clone();
                        let tip = if cap.video {
                            "Reveal clip in folder".to_owned()
                        } else if cap.title.is_empty() || cap.title == "Screenshot" {
                            "View screenshot".to_owned()
                        } else {
                            cap.title.clone()
                        };
                        let is_video = cap.video;
                        div()
                            .id(("capture-thumb", idx))
                            .relative()
                            .w(rems(thumb_w))
                            .h(rems(thumb_h))
                            .rounded(rems(0.9))
                            .overflow_hidden()
                            .bg(rgba(0x101010b3))
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.85))
                            .when_some(image, |d, image| {
                                d.child(image_layers(image, None, 0.9))
                            })
                            .when(is_video, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(rems(0.35))
                                        .right(rems(0.35))
                                        .px(rems(0.45))
                                        .py(rems(0.15))
                                        .rounded_full()
                                        .bg(rgba(0x000000b3))
                                        .child("Clip"),
                                )
                            })
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if is_video {
                                    let folder = PathBuf::from(&open_path);
                                    #[cfg(windows)]
                                    cx.open_url(&folder.to_string_lossy());
                                    #[cfg(not(windows))]
                                    cx.reveal_path(&folder);
                                } else {
                                    this.open_capture(open_path.clone(), label.clone(), window, cx);
                                }
                            }))
                    },
                ));
            card = card.child(strip);
        }

        card
    }

    fn save_note(&mut self, cx: &mut Context<Self>) {
        let text = self.extras.note_input.read(cx).as_str().to_owned();
        let backend = self.backend.clone();
        let game = self.game.clone();
        self.extras.save_task = Some(cx.spawn(async move |this, cx| {
            let saved_text = text.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.save_game_note(&game, &text) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.extras.note_editing = false;
                        this.extras.note_status = None;
                        let notes = this.extras.notes.get_or_insert_with(Default::default);
                        notes.local_text = saved_text.trim().to_owned();
                    }
                    Err(error) => {
                        this.extras.note_status = Some(error);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn news_section(&self, items: &[NewsItem]) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(rems(0.9))
            .w_full()
            .children(items.iter().enumerate().map(|(idx, item)| {
                let url = item.url.clone();
                let meta = [item.source.as_str(), item.date.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                panel()
                    .id(("news-card", idx))
                    .gap(rems(0.5))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0x282828b3)))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.75))
                            .child(
                                paragraph(item.title.clone())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(icon("external")),
                    )
                    .when(!meta.is_empty(), |d| d.child(muted(meta)))
                    .when(!item.summary.is_empty(), |d| {
                        d.child(paragraph(item.summary.clone()).line_clamp(3))
                    })
            }))
    }

    pub(super) fn dlc_section(&self, items: &[DlcItem]) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(rems(0.75))
            .w_full()
            .children(items.iter().enumerate().map(|(idx, item)| {
                let url = item.url.clone();
                panel()
                    .id(("dlc-card", idx))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(rems(1.))
                    .py(rems(1.))
                    .when_some(url, |d, url| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgba(0x282828b3)))
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.2))
                            .flex_1()
                            .min_w_0()
                            .child(paragraph(item.name.clone()).font_weight(FontWeight::SEMIBOLD))
                            .when_some(item.price.clone().filter(|_| !item.owned), |d, price| {
                                d.child(muted(price))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.65))
                            .when(item.owned, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.35))
                                        .text_color(rgb(0xdce6e1))
                                        .child(icon("check").text_color(rgb(0xdce6e1)))
                                        .child("Owned"),
                                )
                            })
                            .when(item.url.is_some(), |d| d.child(icon("external"))),
                    )
            }))
    }

    pub(super) fn community_section(&self, items: &[CommunityItem]) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(rems(0.75))
            .w_full()
            .children(items.iter().enumerate().map(|(idx, item)| {
                let url = item.url.clone();
                panel()
                    .id(("community-card", idx))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(rems(1.))
                    .py(rems(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0x282828b3)))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.2))
                            .flex_1()
                            .min_w_0()
                            .child(paragraph(item.title.clone()).font_weight(FontWeight::SEMIBOLD))
                            .when(!item.meta.is_empty(), |d| d.child(muted(item.meta.clone()))),
                    )
                    .child(icon("external"))
            }))
    }

    pub(super) fn specs_popup(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.extras.specs_open {
            return div().into_any_element();
        }
        let Some(data) = self.data.as_ref() else {
            return div().into_any_element();
        };
        let mut content = div()
            .id("specs-popup-scroll")
            .flex()
            .flex_col()
            .gap(rems(1.))
            .max_h(rems(34.))
            .overflow_y_scroll();

        if !data.languages.is_empty() {
            let header_row = div()
                .flex()
                .items_center()
                .gap(rems(0.75))
                .px(rems(0.75))
                .pb(rems(0.2))
                .child(muted("Language").flex_1())
                .child(muted("Interface").w(rems(6.)).text_center())
                .child(muted("Audio").w(rems(5.)).text_center())
                .child(muted("Subtitles").w(rems(6.)).text_center());
            let mut table = div().flex().flex_col().gap(rems(0.3)).child(header_row);
            for lang in &data.languages {
                let mark = |yes: bool| {
                    div()
                        .flex()
                        .justify_center()
                        .when(yes, |d| d.child(icon("check")))
                        .when(!yes, |d| d.child(muted("—")))
                };
                table = table.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.75))
                        .px(rems(0.75))
                        .py(rems(0.45))
                        .rounded(rems(0.7))
                        .bg(rgba(0xffffff0f))
                        .child(paragraph(lang.name.clone()).flex_1())
                        .child(mark(lang.interface).w(rems(6.)))
                        .child(mark(lang.audio).w(rems(5.)))
                        .child(mark(lang.subtitles).w(rems(6.))),
                );
            }
            content = content.child(table);
        }

        if !data.accessibility.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.45))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(rems(1.15))
                            .child("Accessibility"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(rems(0.45))
                            .children(data.accessibility.iter().cloned().map(feature_pill)),
                    ),
            );
        }

        self.blurred_modal(
            "specs-popup",
            44.,
            "Languages & Accessibility",
            content.into_any_element(),
            cx,
        )
    }

    pub(super) fn capture_popup(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((path, title)) = self.extras.active_capture.clone() else {
            return div().into_any_element();
        };
        let reveal_path = PathBuf::from(&path);
        let heading_title = if title.is_empty() || title == "Screenshot" {
            "Capture".to_owned()
        } else {
            title
        };
        let folder_btn = crate::header::button_tooltip(
            crate::header::button("capture-reveal", "document-open-symbolic", false).on_click(
                move |_, _, cx| {
                    #[cfg(windows)]
                    cx.open_url(&reveal_path.to_string_lossy());
                    #[cfg(not(windows))]
                    cx.reveal_path(&reveal_path);
                },
            ),
            "Show in folder",
        )
        .into_any_element();
        let body = div()
            .relative()
            .w_full()
            .aspect_ratio(16. / 9.)
            .rounded(rems(1.))
            .overflow_hidden()
            .bg(rgba(0x101010b3))
            .when_some(self.extras.active_capture_image.clone(), |d, image| {
                d.child(image_layers(image, None, 1.0))
            })
            .into_any_element();
        self.blurred_modal_with_action(
            "capture-popup",
            62.,
            heading_title,
            Some(folder_btn),
            body,
            cx,
        )
    }

    fn blurred_modal(
        &self,
        id: &'static str,
        width: f32,
        title: &'static str,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.blurred_modal_with_action(id, width, title.to_owned(), None, content, cx)
    }

    fn blurred_modal_with_action(
        &self,
        id: &'static str,
        width: f32,
        title: String,
        header_action: Option<AnyElement>,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::views::modal(width, |dialog| {
            dialog
                .track_focus(&self.extras.modal_focus)
                .max_h(relative(0.85))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &crate::ClearSearch, window, cx| {
                    this.close_extra_modals(window, cx);
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        this.close_extra_modals(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(1.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.3))
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.25))
                                .children(header_action)
                                .child(
                                    crate::header::button((id, 1usize), "close", false).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.close_extra_modals(window, cx)
                                        }),
                                    ),
                                ),
                        ),
                )
                .child(content)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_extra_modals(window, cx);
                cx.stop_propagation();
            }),
        )
        .into_any_element()
    }
}

fn feature_pill(label: String) -> Div {
    div()
        .px(rems(0.8))
        .py(rems(0.32))
        .rounded_full()
        .bg(rgba(0xffffff12))
        .text_color(rgb(0xdce6e1))
        .child(label)
}

fn normalize_label(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn concise_features(data: &Details) -> Vec<String> {
    let mut raw = Vec::new();
    if let Some(ctrl) = &data.controller_support {
        raw.push(ctrl.clone());
    }
    for cap in &data.capabilities {
        let norm = normalize_label(cap);
        if !norm.is_empty() && !raw.iter().any(|existing| normalize_label(existing) == norm) {
            raw.push(cap.clone());
        }
    }

    let has_specific_coop = raw.iter().any(|f| {
        let n = normalize_label(f);
        n != "coop" && n.contains("coop")
    });
    let has_specific_pvp = raw.iter().any(|f| {
        let n = normalize_label(f);
        n != "pvp" && n.contains("pvp")
    });
    let has_specific_mp = has_specific_coop
        || has_specific_pvp
        || raw.iter().any(|f| {
            let n = normalize_label(f);
            n == "coop" || n == "pvp" || n == "mmo"
        });

    raw.into_iter()
        .filter(|f| {
            let n = normalize_label(f);
            if has_specific_coop && n == "coop" {
                return false;
            }
            if has_specific_pvp && n == "pvp" {
                return false;
            }
            if has_specific_mp && n == "multiplayer" {
                return false;
            }
            true
        })
        .take(6)
        .collect()
}

fn genre_pill_content(data: &Details) -> (Vec<String>, Vec<String>) {
    let mut all_tags = Vec::new();
    for tag in data.tags.iter().chain(data.poll_tags.iter()) {
        let norm = normalize_label(tag);
        if !norm.is_empty() && !all_tags.iter().any(|t: &String| normalize_label(t) == norm) {
            all_tags.push(tag.clone());
        }
    }
    if !data.genres.is_empty() {
        let genre_norms: Vec<String> = data.genres.iter().map(|g| normalize_label(g)).collect();
        let extra = all_tags
            .into_iter()
            .filter(|t| !genre_norms.contains(&normalize_label(t)))
            .take(8)
            .collect();
        (data.genres.clone(), extra)
    } else {
        let primary: Vec<String> = all_tags.iter().take(4).cloned().collect();
        let extra: Vec<String> = all_tags.into_iter().skip(4).take(8).collect();
        (primary, extra)
    }
}

#[cfg(test)]
mod tests {
    use super::{concise_features, genre_pill_content};
    use raesir_backend::details::Details;

    #[test]
    fn concise_features_drops_redundant_umbrella_modes() {
        let mut details = Details::default();
        details.controller_support = Some("Full controller support".into());
        details.capabilities = vec![
            "Single-player".into(),
            "Multi-player".into(),
            "Co-op".into(),
            "Online Co-op".into(),
            "Steam Cloud".into(),
            "Family Sharing".into(),
        ];
        assert_eq!(
            concise_features(&details),
            vec![
                "Full controller support",
                "Single-player",
                "Online Co-op",
                "Steam Cloud",
                "Family Sharing",
            ]
        );
    }

    #[test]
    fn genre_pill_deduplicates_tags_into_tooltip_or_fallback() {
        let mut with_genres = Details::default();
        with_genres.genres = vec!["Action".into(), "RPG".into()];
        with_genres.tags = vec![
            "RPG".into(),
            "Open World Survival Craft".into(),
            "Survival".into(),
        ];
        let (labels, extra) = genre_pill_content(&with_genres);
        assert_eq!(labels, vec!["Action", "RPG"]);
        assert_eq!(extra, vec!["Open World Survival Craft", "Survival"]);

        let mut tags_only = Details::default();
        tags_only.tags = vec![
            "Survival".into(),
            "Crafting".into(),
            "Open World".into(),
            "Co-op".into(),
            "Base Building".into(),
        ];
        let (labels, extra) = genre_pill_content(&tags_only);
        assert_eq!(labels, vec!["Survival", "Crafting", "Open World", "Co-op"]);
        assert_eq!(extra, vec!["Base Building"]);
    }
}
