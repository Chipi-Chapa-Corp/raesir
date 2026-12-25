use super::{extras::{compact_count, format_last_played, genres_and_tags}, *};
use crate::header::button_tooltip;
use crate::library_tools_ui::tier_palette;
use gpui_ce_elements::editable_text::text_input;
use raesir_backend::{
    game_props::format_bytes,
    hltb::{HltbEntry, format_hours},
    store_search::{EligibilityVerdict, store_display_name},
    sync::{COMPLETION_STATUSES, TIER_GRADES},
};

use std::path::Path;

const CONTROL_HEIGHT: f32 = 3.3;
const TOOL_SIZE: f32 = CONTROL_HEIGHT - 0.6;

fn focus_fill(control: Stateful<Div>, focused: bool) -> Stateful<Div> {
    control.when(focused, |d| d.bg(rgba(theme::FOCUSED)))
}

fn below(bounds: Bounds<Pixels>, window: &Window) -> Point<Pixels> {
    point(bounds.left(), bounds.bottom() + window.rem_size() * 0.4)
}

fn tool(id: &'static str, glyph: impl IntoElement, label: &'static str) -> Stateful<Div> {
    button_tooltip(
        header::button_shell(id, false)
            .size(rems(TOOL_SIZE))
            .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
            .child(glyph),
        label,
    )
}

fn round_button(id: &'static str, glyph: &'static str, label: &'static str) -> Stateful<Div> {
    button_tooltip(
        pill()
            .id(id)
            .size(rems(CONTROL_HEIGHT))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
            .child(icon(glyph)),
        label,
    )
}

fn control_group() -> Div {
    segmented().min_h(rems(CONTROL_HEIGHT))
}

fn control_row() -> Div {
    div().flex().flex_wrap().items_center().gap(rems(0.65))
}

fn icon_segment(id: &'static str, glyph: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    segment_base(id, label)
        .flex_row_reverse()
        .gap(rems(0.5))
        .hover(|s| s.bg(rgba(theme::HOVER_WASH)))
        .child(icon(glyph))
}

fn stat(
    id: &'static str,
    glyph: Svg,
    value: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .min_w_0()
        .px(rems(1.))
        .py(rems(0.7))
        .rounded(rems(1.2))
        .bg(rgba(theme::BAR_BG))
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .text_size(rems(1.4))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(glyph.size(rems(1.25)).flex_none())
                .child(div().truncate().child(value.into())),
        )
        .child(muted(label).truncate())
}

fn stat_row(tiles: Vec<AnyElement>) -> Option<Div> {
    (!tiles.is_empty()).then(|| {
        div().w_full().flex().flex_wrap().gap(rems(0.65)).children(
            tiles
                .into_iter()
                .map(|tile| div().flex_1().min_w(rems(10.5)).child(tile)),
        )
    })
}

fn stat_skeletons() -> Vec<AnyElement> {
    (0..4)
        .map(|_| skeleton_block(10.5, 5.4).w_full().into_any_element())
        .collect()
}

fn stat_link(stat: Stateful<Div>) -> Stateful<Div> {
    stat.cursor_pointer()
        .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
}

fn critic_stat(
    id: &'static str,
    score: u32,
    label: impl Into<SharedString>,
    tip: String,
    url: Option<String>,
) -> Stateful<Div> {
    stat(id, icon("external"), score.to_string(), label)
        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
        .when_some(url, |d, url| {
            stat_link(d).on_click(move |_, _, cx| open_link(&url, cx))
        })
}

fn playthrough_times(entry: &HltbEntry) -> Vec<(&'static str, &'static str, f64)> {
    let mut times = vec![
        ("details-hltb-main", "Main story", entry.main_story),
        ("details-hltb-extra", "Main + extra", entry.main_extra),
        ("details-hltb-full", "Completionist", entry.completionist),
    ];
    times.retain(|(_, _, hours)| *hours > 0.);
    if times.is_empty() {
        times.extend(
            entry
                .all_styles
                .filter(|hours| *hours > 0.)
                .map(|hours| ("details-hltb-average", "Average playthrough", hours)),
        );
    }
    times
}

impl DetailsPage {
    pub(super) fn game_header(
        &mut self,
        info: Option<&Details>,
        cx: &mut Context<Self>,
    ) -> HeaderArt {
        let headline = match self.hero_logo.clone() {
            Some(logo) => {
                let (w, h) = crate::console::deck_mode::logo_rems(&logo, 25., 4.8);
                div().child(
                    img(logo)
                        .w(rems(w))
                        .h(rems(h))
                        .object_fit(ObjectFit::Contain),
                )
            }
            None => div()
                .text_size(rems(2.6))
                .line_height(relative(1.15))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(self.game.title.clone()),
        };
        let meta = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(rems(0.9))
            .child(headline)
            .child(self.overview(cx))
            .child(self.header_actions(cx))
            .children(self.action_error().map(|error| {
                div()
                    .text_color(rgb(theme::WARNING))
                    .whitespace_normal()
                    .child(error)
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.65))
                    .children(self.reception_stats(info, cx))
                    .children(self.time_stats(cx)),
            );
        HeaderArt {
            poster: self.header_image(),
            metadata: Some(meta.into_any_element()),
            format: ArtFormat::Game(2. / 3.),
        }
    }

    fn action_error(&self) -> Option<String> {
        let progress = self.download_progress.as_ref().filter(|p| {
            !crate::downloads::needs_xbox_sign_in(p) && !crate::downloads::needs_epic_v2_sign_in(p)
        })?;
        match progress.error {
            Some(error) => Some(error.message_for(&self.game.store).to_owned()),
            None => (progress.phase == raesir_backend::steam_control::Phase::Failed)
                .then(|| progress.label()),
        }
    }

    fn launcher_action(
        &self,
        kind: &'static str,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let owner = self.owner.clone();
        let key = self.game.key.clone();
        move |_, _, cx| {
            owner
                .update(cx, |this, cx| this.action(key.clone(), kind, cx))
                .ok();
        }
    }

    fn menu_action(
        &self,
        kind: &'static str,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let owner = self.owner.clone();
        let key = self.game.key.clone();
        move |_, window, cx| {
            owner
                .update(cx, |this, cx| {
                    this.run_game_menu_action(key.clone(), kind, window, cx)
                })
                .ok();
        }
    }

    fn focused_action(&self) -> Option<&'static str> {
        match self.pad_focus {
            Some(DetailsPadFocus::Action(idx)) => self.details_action_kinds().get(idx).copied(),
            _ => None,
        }
    }

    fn header_actions(&self, cx: &mut Context<Self>) -> Div {
        let focused_kind = self.focused_action();
        let setup = self.setup_links();
        let menu_bounds = self.extras.menu_bounds.clone();
        control_row()
            .children(self.primary_action(focused_kind))
            .children(self.modded_action(focused_kind == Some("launch-modded")))
            .when(!setup.is_empty(), |d| {
                d.child(control_group().children(setup.into_iter().map(
                    |(kind, glyph, label)| {
                        focus_fill(icon_segment(kind, glyph, label), focused_kind == Some(kind))
                            .on_click(self.menu_action(kind))
                    },
                )))
            })
            .children(self.storage_group(focused_kind))
            .child(
                focus_fill(
                    round_button("details-menu", "ellipsis", "More"),
                    focused_kind == Some("menu"),
                )
                .on_prepaint(move |paint, _, _| menu_bounds.set(paint.bounds))
                .on_click(cx.listener(|this, _, window, cx| {
                    let key = this.game.key.clone();
                    let origin = this.menu_origin(window);
                    this.owner
                        .update(cx, |owner, cx| owner.open_game_menu(key, origin, cx))
                        .ok();
                })),
            )
    }

    pub(super) fn menu_origin(&self, window: &Window) -> Point<Pixels> {
        below(self.extras.menu_bounds.get(), window)
    }

    fn primary_action(&self, focused_kind: Option<&'static str>) -> Option<Stateful<Div>> {
        let owner = self.owner.clone();
        let key = self.game.key.clone();
        let installable = raesir_backend::actions::can_install(&self.game);
        let play_button = self.play_button;
        let working = self.download_progress.as_ref().filter(|p| {
            play_button.is_none()
                && raesir_backend::actions::install_limitation(&self.game).is_none()
                && crate::downloads::has_primary_action(p)
        });
        let free_steam_install = (!installable
            && self.game.launch.is_none()
            && working.is_none()
            && play_button.is_none()
            && self.steam_claim_available)
            .then(|| {
                self.store_offers.iter().find_map(|offer| {
                    let unavailable = matches!(
                        offer.eligibility.verdict,
                        EligibilityVerdict::Incompatible | EligibilityVerdict::Unavailable
                    );
                    (offer.game.store == "steam"
                        && !offer.owned_on_store
                        && !unavailable
                        && offer.price.as_ref().is_some_and(|p| p.is_free))
                    .then(|| {
                        let appid = offer.game.id.parse::<u32>().ok()?;
                        Some((offer.game.key.clone(), appid, offer.game.title.clone()))
                    })
                    .flatten()
                })
            })
            .flatten();
        let installs = installable || free_steam_install.is_some();
        if !installs && self.game.launch.is_none() && working.is_none() && play_button.is_none() {
            return None;
        }
        let label = if installs { "Install" } else { "Play" };
        let tip = play_button
            .map(|button| button.tooltip().to_owned())
            .or_else(|| working.map(crate::downloads::button_tip))
            .unwrap_or_else(|| {
                if installable {
                    self.game
                        .install
                        .as_ref()
                        .and_then(|a| a.note.clone())
                        .unwrap_or_else(|| "Install".into())
                } else if free_steam_install.is_some() {
                    "Install free on Steam".into()
                } else {
                    "Play".into()
                }
            });
        let button = game_action_button(
            play_button.map_or("details-primary-action", PlayButton::element_id),
            play_button,
            working,
            if installs { "install" } else { "play" },
            Some(label),
            Some(tip),
        )
        .h(rems(CONTROL_HEIGHT))
        .min_w(rems(CONTROL_HEIGHT))
        .on_click(move |_, _, cx| {
            owner
                .update(cx, |this, cx| {
                    if let Some((offer_key, appid, title)) = &free_steam_install {
                        this.claim_steam_free(offer_key.clone(), *appid, true, title.clone(), cx);
                        return;
                    }
                    match play_button {
                        Some(button) if button.can_quit() => this.action(key.clone(), "quit", cx),
                        None if !this.primary_download_action(&key, cx) => {
                            let kind = if installable { "install" } else { "launch" };
                            this.action(key.clone(), kind, cx);
                        }
                        _ => {}
                    }
                })
                .ok();
        });
        let focused = matches!(
            focused_kind,
            Some("quit" | "download" | "launch" | "install")
        );
        Some(button.when(focused, theme::focus_ring))
    }

    fn modded_action(&self, focused: bool) -> Option<Stateful<Div>> {
        let working = self.download_progress.as_ref().is_some_and(|p| {
            raesir_backend::actions::install_limitation(&self.game).is_none()
                && crate::downloads::has_primary_action(p)
        });
        let launchable =
            self.game.modded_launch || self.game.mods.as_ref().is_some_and(|m| m.launchable);
        (self.play_button.is_none() && !working && launchable).then(|| {
            focus_fill(
                game_action_button(
                    "details-launch-modded",
                    None,
                    None,
                    "mods",
                    Some("Play modded"),
                    None,
                )
                .h(rems(CONTROL_HEIGHT))
                .on_click(self.launcher_action("launch-modded")),
                focused,
            )
        })
    }

    pub(super) fn setup_links(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let local = raesir_backend::catalog::local(&self.game.installations);
        [
            (
                ("mods", "mods", "Mods"),
                raesir_backend::mods::can_browse_mods(&self.game),
            ),
            (("settings", "menu", "Settings"), self.store_offers.is_empty()),
            (
                ("saves", "save", "Saves"),
                self.backend.save_settings().enabled && (local || self.game.in_library),
            ),
        ]
        .into_iter()
        .filter_map(|(link, enabled)| enabled.then_some(link))
        .collect()
    }

    pub(super) fn has_store_page(&self) -> bool {
        self.game.store_page.is_some() || self.store_url().is_some()
    }

    pub(super) fn can_uninstall(&self) -> bool {
        raesir_backend::catalog::local(&self.game.installations)
            && self.game.uninstall.is_some()
            && self.play_button.is_none()
            && !self.download_progress.as_ref().is_some_and(|p| p.active())
    }

    pub(crate) fn install_folder(&self) -> Option<&Path> {
        let props = self.extras.properties.as_ref()?;
        props.size_bytes?;
        props.install_path.as_deref().map(Path::new)
    }

    fn storage_group(&self, focused_kind: Option<&'static str>) -> Option<Div> {
        let size = self.extras.properties.as_ref().and_then(|props| {
            self.install_folder()?;
            let tip = match &props.build_id {
                Some(build) => format!("Open install folder · Build {build}"),
                None => "Open install folder".to_owned(),
            };
            Some(
                focus_fill(
                    icon_segment("folder", "other", format_bytes(props.size_bytes?)),
                    focused_kind == Some("folder"),
                )
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                .on_click(self.menu_action("folder")),
            )
        });
        let uninstall = self.can_uninstall().then(|| {
            focus_fill(
                tool("uninstall", icon("trash"), "Uninstall"),
                focused_kind == Some("uninstall"),
            )
            .on_click(self.menu_action("uninstall"))
        });
        (size.is_some() || uninstall.is_some())
            .then(|| control_group().children(size).children(uninstall))
    }

    fn reception_stats(&self, info: Option<&Details>, cx: &mut Context<Self>) -> Option<Div> {
        let mut tiles: Vec<AnyElement> = Vec::new();
        if let Some(data) = info {
            tiles.extend(data.score().map(|score| {
                let label = data.scores.join(" · ");
                stat_link(stat(
                    "details-score",
                    favorite_icon(true),
                    format!("{score:.1}"),
                    "Player rating",
                ))
                .on_click(
                    cx.listener(|this, _, window, cx| this.scroll_to_reviews(window, cx)),
                )
                .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
                .into_any_element()
            }));
            tiles.extend(data.metacritic.as_ref().map(|mc| {
                critic_stat(
                    "details-metacritic",
                    mc.score,
                    "Metacritic",
                    format!("Metacritic {}/100", mc.score),
                    mc.url.clone(),
                )
                .into_any_element()
            }));
            tiles.extend(data.opencritic.as_ref().map(|oc| {
                let label = if oc.tier.is_empty() {
                    "OpenCritic".to_owned()
                } else {
                    format!("OpenCritic · {}", oc.tier)
                };
                let recommended = oc
                    .percent_recommended
                    .map(|percent| format!(" · {percent}% of critics recommend"))
                    .unwrap_or_default();
                critic_stat(
                    "details-opencritic",
                    oc.score,
                    label,
                    format!("OpenCritic {}/100{recommended}", oc.score),
                    oc.url.clone(),
                )
                .into_any_element()
            }));
            tiles.extend(data.current_players.map(|count| {
                stat(
                    "details-online-players",
                    icon("users"),
                    compact_count(count),
                    "Playing now",
                )
                .when(self.resolved_steam_appid().is_some(), |d| {
                    stat_link(d).on_click(cx.listener(|this, _, window, cx| {
                        this.open_online_stats(window, cx)
                    }))
                })
                .into_any_element()
            }));
        } else if self.loading {
            tiles = stat_skeletons();
        }
        stat_row(tiles)
    }

    fn time_stats(&self, cx: &mut Context<Self>) -> Option<Div> {
        let mut tiles: Vec<AnyElement> = Vec::new();
        tiles.extend(self.playtime_seconds().map(|seconds| {
            stat_link(stat(
                "details-playtime",
                icon("gamepad"),
                format_hours(seconds as f64 / 3600.),
                "You played",
            ))
            .tooltip(|_, cx| cx.new(|_| Tooltip("Session history".into())).into())
            .on_click(cx.listener(|this, _, window, cx| this.open_playtime(window, cx)))
            .into_any_element()
        }));
        tiles.extend(self.last_played().map(|timestamp| {
            stat(
                "details-last-played",
                icon("clock"),
                format_last_played(timestamp),
                "Last played",
            )
            .tooltip(move |_, cx| {
                let date = raesir_backend::details::display_date(&timestamp.to_string());
                cx.new(|_| Tooltip(date)).into()
            })
            .into_any_element()
        }));
        if let Some(entry) = &self.hltb {
            tiles.extend(playthrough_times(entry).into_iter().map(|(id, label, hours)| {
                let tip = entry.tooltip_text();
                stat(id, icon("clock"), format_hours(hours), label)
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                    .into_any_element()
            }));
        }
        if tiles.is_empty() && self.loading {
            tiles = stat_skeletons();
        }
        stat_row(tiles)
    }

    pub(crate) fn open_personal(&mut self, cx: &mut Context<Self>) {
        self.extras.personal_open = true;
        cx.notify();
    }

    pub(super) fn personal_popover(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.extras.personal_open.then(|| {
            popover_layer(
                self.menu_origin(window),
                self.personal_controls(cx),
                cx.listener(|this, _, window, cx| this.close_personal(window, cx)),
            )
        })
    }

    fn close_personal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_collection(false, window, cx);
        self.extras.personal_open = false;
    }

    pub(super) fn dismiss_personal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.extras.adding_collection {
            self.finish_collection(false, window, cx);
        } else {
            self.close_personal(window, cx);
        }
    }

    fn personal_controls(&self, cx: &mut Context<Self>) -> Div {
        let personal = &self.extras.personal;
        let favourite = personal.favourite;
        let tiers = control_group().children(TIER_GRADES.iter().enumerate().map(|(i, &grade)| {
                    let active = personal.tier.as_deref() == Some(grade);
                    let palette = tier_palette(grade);
                    segment_base(("details-tier", i), grade)
                        .w(rems(TOOL_SIZE))
                        .px_0()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(if active { palette.fg } else { palette.accent }))
                        .when(active, |d| d.bg(rgba(palette.badge_bg)))
                        .hover(move |s| s.bg(rgba(palette.wash)).text_color(rgb(palette.fg)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mutate_personal(
                                move |p| p.tier = (!active).then(|| grade.into()),
                                cx,
                            );
                        }))
                }));
        let favourite_toggle = tool(
            "details-favourite",
            favorite_icon(favourite),
            if favourite {
                "Remove from favorites"
            } else {
                "Add to favorites"
            },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.mutate_personal(move |p| p.favourite = !favourite, cx);
        }));
        theme::ink_popover()
            .rounded(rems(1.4))
            .p(rems(0.9))
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(tiers)
                    .child(favourite_toggle),
            )
            .child(control_group().children(COMPLETION_STATUSES.iter().enumerate().map(
                |(i, &(key, label))| {
                    let active = personal.status.as_deref() == Some(key);
                    segment(("details-status", i), label, active).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.mutate_personal(
                                move |p| p.status = (!active).then(|| key.into()),
                                cx,
                            );
                        },
                    ))
                },
            )))
            .child(self.collection_controls(cx))
    }

    fn collection_controls(&self, cx: &mut Context<Self>) -> Div {
        control_group()
            .self_start()
            .max_w(rems(27.))
            .flex_wrap()
            .children(self.extras.personal.tags.iter().enumerate().map(|(i, tag)| {
                let removed = tag.clone();
                segment(("details-tag", i), tag.clone(), false)
                    .child(icon("close").size(rems(0.8)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let tag = removed.clone();
                        this.mutate_personal(
                            move |p| {
                                p.tags.remove(&tag);
                            },
                            cx,
                        );
                    }))
            }))
            .when(!self.extras.adding_collection, |d| {
                d.child(
                    tool(
                        "details-add-collection",
                        icon("tag-add-symbolic"),
                        "Add to collection",
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.extras.adding_collection = true;
                        window.focus(&this.extras.collection_input.focus_handle(cx), cx);
                        cx.notify();
                    })),
                )
            })
            .when(self.extras.adding_collection, |d| {
                d.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" {
                        this.finish_collection(true, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div().w(rems(12.)).px(rems(0.75)).flex().items_center().child(
                        text_input("details-collection-input")
                            .state(self.extras.collection_input.downgrade())
                            .placeholder("Collection name")
                            .placeholder_color(rgb(theme::TEXT_DIM))
                            .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                            .selection_color(rgb_to_hsla(rgba(theme::ACCENT_HOVER)))
                            .caret_blink_interval_500ms()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_x_scroll()
                            .text_color(rgb(theme::TEXT_HI)),
                    ),
                )
                .child(
                    tool("details-collection-save", icon("check"), "Add").on_click(cx.listener(
                        |this, _, window, cx| this.finish_collection(true, window, cx),
                    )),
                )
                .child(
                    tool("details-collection-cancel", icon("close"), "Cancel").on_click(
                        cx.listener(|this, _, window, cx| this.finish_collection(false, window, cx)),
                    ),
                )
            })
    }

    fn finish_collection(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .extras
            .collection_input
            .read(cx)
            .as_str()
            .trim()
            .to_owned();
        self.extras.adding_collection = false;
        self.extras
            .collection_input
            .update(cx, |input, cx| input.emplace("", cx));
        window.focus(&self.return_focus, cx);
        if save && !name.is_empty() {
            self.mutate_personal(
                move |p| {
                    p.tags.insert(name);
                },
                cx,
            );
        }
        cx.notify();
    }

    fn overview(&self, cx: &mut Context<Self>) -> Div {
        control_row()
            .text_color(rgb(theme::TEXT_MID))
            .child(self.platform_control(cx))
            .when(self.has_store_page(), |d| {
                d.child(
                    focus_fill(
                        bubble()
                            .id("store")
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
                            .child(icon("store"))
                            .child("Store page"),
                        self.focused_action() == Some("store"),
                    )
                    .on_click(self.menu_action("store")),
                )
            })
            .children(self.compatibility.map(|status| {
                bubble()
                    .children(status.badge.map(|badge| badge.icon().size(rems(1.4))))
                    .child(status.label)
            }))
    }

    fn platform_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let client = raesir_backend::catalog::client_label(&self.game.client);
        let handoff =
            self.game.in_library && raesir_backend::actions::library_handoff_allowed(&self.game);
        let on_this_os = self
            .game
            .client_os
            .contains(&raesir_backend::model::Os::host());
        let current = |control: Stateful<Div>| {
            control.when(handoff, |d| {
                let label = if on_this_os {
                    format!("Open in {client} library")
                } else {
                    "Client library is on another OS".into()
                };
                d.tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
                    .map(|d| {
                        if on_this_os {
                            d.cursor_pointer().on_click(self.launcher_action("library"))
                        } else {
                            d.opacity(0.6)
                        }
                    })
            })
        };
        if self.library_variants.len() < 2 {
            return current(
                bubble()
                    .id("details-client")
                    .when(handoff && on_this_os, |d| {
                        d.hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
                    })
                    .child(icon(client_icon(client, &self.game.store)))
                    .child(client.to_owned()),
            )
            .into_any_element();
        }
        control_group()
            .children(self.library_variants.iter().enumerate().map(|(i, variant)| {
                let active = variant.key == self.game.key;
                let option = segment(
                    ("lib-variant", i),
                    store_display_name(&variant.store),
                    active,
                )
                .child(icon(client_icon(&variant.client, &variant.store)).size(rems(1.25)));
                if active {
                    return current(option);
                }
                let key = variant.key.clone();
                option.on_click(cx.listener(move |this, _, _, cx| {
                    this.owner
                        .update(cx, |launcher, cx| {
                            launcher.details = None;
                            launcher.open_details(&key, cx);
                        })
                        .ok();
                }))
            }))
            .into_any_element()
    }
}

pub(super) fn credits(data: &Details) -> Option<Div> {
    let rating = rating_image(&data.age_rating);
    let rating_text = if rating.is_some() {
        String::new()
    } else {
        data.age_rating.clone()
    };
    let publishers = if data.publishers == data.developers {
        String::new()
    } else {
        data.publishers.join(", ")
    };
    let mut facts = vec![
        ("Developer", data.developers.join(", ")),
        ("Publisher", publishers),
        ("Released", data.released.clone()),
        ("Genres", genres_and_tags(data).0.join(" · ")),
        ("Age rating", rating_text),
    ];
    facts.retain(|(_, value)| !value.is_empty());
    (rating.is_some() || !facts.is_empty()).then(|| {
        div()
            .flex()
            .gap(rems(0.65))
            .children(rating.map(|image| {
                img(image)
                    .h(rems(4.8))
                    .w(rems(3.6))
                    .flex_none()
                    .object_fit(ObjectFit::Contain)
            }))
            .children(facts.into_iter().map(|(label, value)| {
                let full = value.clone();
                div()
                    .id(label)
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(full.clone())).into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .min_h(rems(4.8))
                    .px(rems(1.))
                    .rounded(rems(1.2))
                    .bg(rgba(0xffffff0c))
                    .child(muted(label))
                    .child(div().truncate().child(value))
            }))
    })
}
