use super::*;
use raesir_backend::{
    game_sessions::{
        GameSessionHistory, format_duration, format_hours, format_session_timestamp, today_utc,
    },
    player_stats::{Achievement, PlayerStats},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AchievementRow {
    SectionHeader {
        title: String,
        unlocked: usize,
        total: usize,
        is_dlc: bool,
    },
    Item(usize),
    HiddenToggle(usize),
}

impl AchievementRow {
    fn item_index(&self) -> Option<usize> {
        match *self {
            Self::Item(i) => Some(i),
            Self::SectionHeader { .. } | Self::HiddenToggle(_) => None,
        }
    }
}

fn build_achievement_rows(stats: &PlayerStats, hidden_expanded: bool) -> Vec<AchievementRow> {
    let ordered = stats.by_progress();
    let mut visible = Vec::with_capacity(ordered.len());
    let mut hidden = Vec::new();
    for i in ordered {
        if stats.achievements[i].concealed() {
            hidden.push(i);
        } else {
            visible.push(i);
        }
    }
    let sections = stats.sections(&visible);
    let mut rows = Vec::with_capacity(visible.len() + sections.len() + hidden.len() + 1);
    if sections.is_empty() {
        rows.extend(visible.into_iter().map(AchievementRow::Item));
    } else {
        for section in sections {
            let title = section
                .group
                .map(|g| {
                    if g.name.trim().is_empty() {
                        format!("Group {}", g.id)
                    } else {
                        g.name.clone()
                    }
                })
                .unwrap_or_else(|| "Other".into());
            let unlocked = section
                .indices
                .iter()
                .filter(|&&i| stats.achievements.get(i).is_some_and(|a| a.unlocked))
                .count();
            let total = section.indices.len();
            let is_dlc = section.group.is_some_and(|g| {
                g.dlc_app_id.is_some()
                    || (g.id.len() == 3
                        && g.id.bytes().all(|b| b.is_ascii_digit())
                        && g.id != "000")
            });
            rows.push(AchievementRow::SectionHeader {
                title,
                unlocked,
                total,
                is_dlc,
            });
            rows.extend(section.indices.into_iter().map(AchievementRow::Item));
        }
    }
    if !hidden.is_empty() {
        rows.push(AchievementRow::HiddenToggle(hidden.len()));
        if hidden_expanded {
            rows.extend(hidden.into_iter().map(AchievementRow::Item));
        }
    }
    rows
}

fn hours(seconds: u64) -> String {
    if seconds < 3600 {
        return format!("Played {}", format_duration(seconds));
    }
    let n = seconds as f64 / 3600.;
    if n.fract() < 0.05 {
        format!("Played {n:.0} hours")
    } else {
        format!("Played {n:.1} hours")
    }
}
/// Mirrors the achievements panel row for row so loading does not change its height.
fn stats_skeleton() -> Div {
    let playtime = div()
        .rounded(rems(0.35))
        .bg(rgba(0xffffff20))
        .text_color(gpui::transparent_black())
        .child(hours(36_000));
    stats_panel()
        .child(div().w_full().flex().whitespace_nowrap().child(playtime))
        .child(
            div()
                .flex()
                .items_start()
                .gap(rems(0.65))
                .w_full()
                .child(skeleton_block(2.7, 2.7).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(rems(0.05))
                        .child(skeleton_line(0.42))
                        .child(skeleton_line(0.9)),
                ),
        )
        .child(
            div()
                .h(rems(2.7))
                .flex()
                .gap(rems(0.4))
                .overflow_hidden()
                .children((0..8).map(|_| skeleton_block(2.7, 2.7).flex_none())),
        )
}
fn stats_panel() -> Div {
    panel()
        .flex_1()
        .min_w(rems(15.))
        .max_w(rems(26.))
        .p(rems(0.75))
        .gap(rems(0.5))
        .items_stretch()
        .justify_between()
}
fn status(a: &Achievement) -> String {
    let mut parts = Vec::new();
    if let Some(grade) = a.grade {
        parts.push(grade.label().to_owned());
    }
    if let Some(points) = a.points.filter(|&p| p > 0) {
        parts.push(format!("{points} pts"));
    }
    if a.unlocked {
        if a.hardcore {
            parts.push("Hardcore".to_owned());
        }
        if let Some(date) = a.unlocked_at {
            let date = raesir_backend::details::display_date(&date.to_string());
            if !date.is_empty() {
                parts.push(date);
            }
        }
    } else {
        parts.push("Locked".to_owned());
        if a.progress.is_some() {
            parts.push(format!("{:.0}% complete", a.completion() * 100.));
        }
    }
    if let Some(rarity) = a.rarity {
        parts.push(format!("{rarity:.1}% of players"));
    }
    parts.join(" · ")
}
fn rarity_line(a: &Achievement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(rems(0.35))
        .when(a.unlocked && a.rarity.is_some_and(|n| n < 10.), |d| {
            d.child(icon("rare").text_color(rgb(0xf3ce68)).size(rems(1.125)))
        })
        .child(muted(status(a)))
}
fn achievement_image(a: &Achievement, image: Option<Arc<RenderImage>>, size: f32) -> Div {
    let image = div()
        .size_full()
        .flex_none()
        .rounded(rems(0.6))
        .overflow_hidden()
        .bg(rgba(0xffffff12))
        .flex()
        .items_center()
        .justify_center()
        .when_some(image.clone(), |d, image| {
            d.child(
                img(image)
                    .size(rems(size))
                    .aspect_ratio(1.)
                    .rounded(rems(0.6))
                    .object_fit(ObjectFit::Contain),
            )
        })
        .when(image.is_none(), |d| {
            d.child(
                icon(if a.unlocked { "star" } else { "star-empty" })
                    .size(rems(size * 0.55))
                    .text_color(rgb(0xbccfc7)),
            )
        })
        .opacity(if a.unlocked { 1. } else { 0.55 });
    div()
        .relative()
        .size(rems(size))
        .flex_none()
        .rounded(rems(0.6))
        .overflow_hidden()
        .child(image)
        .when(a.unlocked && a.rarity.is_some_and(|n| n < 10.), |d| {
            d.child(div().absolute().inset_0().with_animation(
                SharedString::from(format!("rare-glare-{}", a.id)),
                Animation::new(millis(2400)).repeat(),
                |d, progress| {
                    d.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                paint_achievement_glare(bounds, progress, window);
                            },
                        )
                        .size_full(),
                    )
                },
            ))
        })
}
fn paint_achievement_glare(bounds: Bounds<Pixels>, progress: f32, window: &mut Window) {
    if progress >= 0.32 || bounds.size.width <= px(0.) {
        return;
    }
    let center = (progress / 0.32) * 2.1 - 0.55;
    let radius = (window.rem_size() * 0.6 / bounds.size.width).min(0.5);
    let mut outline = Vec::with_capacity(36);
    for (x, y, angle) in [
        (radius, radius, std::f32::consts::PI),
        (1. - radius, radius, -std::f32::consts::FRAC_PI_2),
        (1. - radius, 1. - radius, 0.),
        (radius, 1. - radius, std::f32::consts::FRAC_PI_2),
    ] {
        for step in 0..=8 {
            let angle = angle + step as f32 * std::f32::consts::PI / 16.;
            outline.push((x + radius * angle.cos(), y + radius * angle.sin()));
        }
    }
    for (side, from, to, colors) in [
        (-1., center - 0.325, center, [0xffdc7a00, 0xffe6a350]),
        (1., center, center + 0.325, [0xffe6a350, 0xffdc7a00]),
    ] {
        let distance =
            |p: (f32, f32)| side * ((p.0 + p.1 - 1.) / std::f32::consts::SQRT_2 + 0.5 - center);
        let mut polygon = Vec::with_capacity(38);
        let mut previous = *outline.last().unwrap();
        let mut previous_distance = distance(previous);
        for &current in &outline {
            let current_distance = distance(current);
            if (previous_distance >= 0.) != (current_distance >= 0.) {
                let t = previous_distance / (previous_distance - current_distance);
                polygon.push((
                    previous.0 + t * (current.0 - previous.0),
                    previous.1 + t * (current.1 - previous.1),
                ));
            }
            if current_distance >= 0. {
                polygon.push(current);
            }
            previous = current;
            previous_distance = current_distance;
        }
        if polygon.len() < 3 {
            continue;
        }
        let position = |p: (f32, f32)| {
            bounds.origin + point(bounds.size.width * p.0, bounds.size.height * p.1)
        };
        let mut path = PathBuilder::fill();
        path.move_to(position(polygon[0]));
        for &p in &polygon[1..] {
            path.line_to(position(p));
        }
        path.close();
        if let Ok(mut path) = path.build() {
            path.bounds = bounds;
            window.paint_path(
                path,
                linear_gradient(
                    135.,
                    linear_color_stop(rgba(colors[0]), from),
                    linear_color_stop(rgba(colors[1]), to),
                ),
            );
        }
    }
}

struct AchievementTooltip {
    achievement: Achievement,
    image: Option<Arc<RenderImage>>,
}
impl Render for AchievementTooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let a = &self.achievement;
        let rem = window.rem_size();
        // Resolve the width before GPUI measures the wrapped text.
        let width = (rem * 26.)
            .min(window.viewport_size().width - rem)
            .max(Pixels::ZERO);
        panel()
            .w(width)
            .p(rems(1.))
            .gap(rems(0.65))
            .text_size(rems(1.125))
            .text_color(rgb(0xf0f8f3))
            .bg(rgba(0x151515f2))
            .shadow_lg()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_none()
                    .items_start()
                    .gap(rems(0.75))
                    .child(achievement_image(a, self.image.clone(), 2.7))
                    .child(
                        div().flex_1().min_w_0().child(
                            review_paragraph(a.name.clone()).font_weight(FontWeight::SEMIBOLD),
                        ),
                    ),
            )
            .when_some(a.description_text(), |d, text| {
                d.child(review_paragraph(text.to_owned()).flex_none())
            })
            .child(rarity_line(a).flex_none())
    }
}
impl DetailsPage {
    fn publish_stats(&mut self, stats: Arc<PlayerStats>, loading: bool, cx: &mut Context<Self>) {
        let loading_changed = self.stats_loading != loading;
        self.stats_loading = loading;
        if self.stats.as_deref() != Some(&*stats) {
            self.set_stats(stats, cx);
        } else if loading_changed {
            cx.notify();
        }
    }

    fn set_stats(&mut self, stats: Arc<PlayerStats>, cx: &mut Context<Self>) {
        let top = self.achievement_rows.logical_scroll_top();
        let anchor = self
            .stats
            .as_ref()
            .and_then(|s| {
                self.achievement_order
                    .get(top.item_ix)
                    .and_then(AchievementRow::item_index)
                    .and_then(|i| s.achievements.get(i))
            })
            .map(|a| a.id.clone());
        self.achievement_order = build_achievement_rows(&stats, self.hidden_achievements_expanded);
        self.achievement_rows
            .reset_with_uniform_height(self.achievement_order.len(), px(self.backend.zoom() * 9.));
        if let Some(index) = anchor.and_then(|id| {
            self.achievement_order.iter().position(|row| {
                row.item_index()
                    .and_then(|i| stats.achievements.get(i))
                    .is_some_and(|a| a.id == id)
            })
        }) {
            self.achievement_rows.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: top.offset_in_item,
            });
        }
        self.stats = Some(stats);
        cx.notify();
    }
    pub(super) fn load_stats(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let game = self.game.clone();
        // Stats seen earlier this session render immediately; the refresh still runs.
        let remembered = backend.remembered_stats(&game);
        if let Some(stats) = &remembered {
            let loading =
                self.game.store == "xbox" && !stats.account.is_empty() && !stats.has_data();
            self.publish_stats(stats.clone(), loading, cx);
        }
        self.stats_task = Some(cx.spawn(async move |this, cx| {
            if remembered.is_none() {
                let cached = cx
                    .background_executor()
                    .spawn({
                        let backend = backend.clone();
                        let game = game.clone();
                        async move {
                            let stats = backend.player_stats(&game, false);
                            backend.warm_achievement_icons(&stats);
                            backend.remember_stats(&game, stats)
                        }
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        let loading = this.game.store == "xbox"
                            && !cached.account.is_empty()
                            && !cached.has_data();
                        this.publish_stats(cached, loading, cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
            let stats = cx
                .background_executor()
                .spawn(async move {
                    let stats = backend.player_stats(&game, true);
                    backend.warm_achievement_icons(&stats);
                    backend.remember_stats(&game, stats)
                })
                .await;
            this.update(cx, |this, cx| {
                this.publish_stats(stats, false, cx);
            })
            .ok();
        }));
    }
    pub(crate) fn game_key(&self) -> &str {
        &self.game.key
    }

    pub(crate) fn refresh_playtime_history(&mut self, cx: &mut Context<Self>) {
        if self.playtime_open {
            self.playtime_history = Some(self.backend.game_session_history(&self.game.key, 30));
        }
        self.load_stats(cx);
        cx.notify();
    }

    pub(super) fn open_playtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_menu = None;
        self.achievements_open = false;
        self.playtime_history = Some(self.backend.game_session_history(&self.game.key, 30));
        self.playtime_open = true;
        self.wheel.reset(-f32::from(self.scroll.offset().y) as f64);
        window.focus(&self.playtime_focus, cx);
        cx.notify();
    }

    pub(super) fn close_playtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playtime_open = false;
        window.focus(&self.return_focus, cx);
        cx.notify();
    }

    pub(super) fn close_achievements(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.achievements_open = false;
        self.achievement_wheel.reset(0.);
        window.focus(&self.return_focus, cx);
        cx.notify();
    }
    pub(super) fn stats_block(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let local_seconds = self.backend.local_playtime_seconds(&self.game.key);
        if self.stats_loading {
            // Most Steam games show an achievements panel; other stores rarely
            // have stats, so reserving space there would collapse on load.
            if self.game.store != "steam" && self.stats.is_none() {
                return (local_seconds > 0).then(|| self.playtime_bubble(local_seconds, cx));
            }
            return Some(stats_skeleton().into_any_element());
        }
        let stats = self.stats.clone();
        let playtime = stats
            .as_ref()
            .and_then(|s| s.playtime_seconds)
            .map(|s| s.max(local_seconds))
            .or((local_seconds > 0).then_some(local_seconds));
        let Some(stats) = stats else {
            return playtime.map(|seconds| self.playtime_bubble(seconds, cx));
        };
        if stats.achievements.is_empty() {
            if let Some(seconds) = playtime {
                return Some(self.playtime_bubble(seconds, cx));
            }
            if let Some(last) = stats.last_played {
                let label = super::extras::format_last_played(last);
                if !label.is_empty() {
                    return Some(bubble().self_start().child(label).into_any_element());
                }
            }
            return None;
        }
        let achievements_focused = self.pad_focus == Some(super::DetailsPadFocus::Achievements);
        let mut block = stats_panel().when(achievements_focused, |d| {
            d.border_1()
                .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
        });
        if playtime.is_some() || stats.last_played.is_some() {
            let last_label = stats
                .last_played
                .map(super::extras::format_last_played)
                .filter(|s| !s.is_empty());
            block = block.child(
                div()
                    .id("playtime-panel-trigger")
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .rounded(rems(0.5))
                    .px(rems(0.4))
                    .py(rems(0.15))
                    .mx(rems(-0.4))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff18)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap(rems(0.5))
                            .when_some(playtime, |d, seconds| {
                                d.child(div().whitespace_nowrap().child(hours(seconds)))
                            })
                            .when_some(last_label, |d, label| {
                                d.child(muted(label).text_size(rems(0.95)))
                            }),
                    )
                    .child(icon("next").size(rems(0.95)).text_color(rgb(0xaabdb4)))
                    .when(!self.playtime_open, |d| {
                        d.tooltip(|_, cx| cx.new(|_| Tooltip("Session history".into())).into())
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_playtime(window, cx);
                    })),
            );
        }
        let featured = stats.featured();
        if let Some(featured) = featured {
            let a = &stats.achievements[featured];
            block = block.child(
                self.preview_achievement(a, "featured", cx)
                    .w_full()
                    .gap(rems(0.65))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.05))
                            .child(
                                paragraph(a.name.clone())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_clamp(2)
                                    .text_ellipsis(),
                            )
                            .when_some(a.description_text(), |d, text| {
                                d.child(paragraph(text.to_owned()).line_clamp(2).text_ellipsis())
                            }),
                    ),
            );
        } else {
            block = block.child(muted(format!(
                "{} hidden achievements",
                stats.achievements.len()
            )));
        }
        let mut icons = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h(rems(2.7))
            .flex_wrap()
            .items_start()
            .gap(rems(0.4))
            .overflow_hidden();
        for index in stats
            .highlights()
            .into_iter()
            .filter(|&i| Some(i) != featured)
            .take(7)
        {
            icons = icons.child(
                self.preview_achievement(&stats.achievements[index], "tile", cx)
                    .flex_none(),
            );
        }
        let tiles = div()
            .id("achievement-preview-row")
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(0.4))
            .child(icons)
            .child(
                div()
                    .id("more-achievements")
                    .size(rems(2.7))
                    .flex_none()
                    .rounded(rems(0.6))
                    .bg(rgba(0xffffff12))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(rgba(0xffffff25)))
                    .child(icon("achievement-more").size(rems(1.35)))
                    .when(!self.achievements_open, |d| {
                        d.tooltip(|_, cx| cx.new(|_| Tooltip("All achievements".into())).into())
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.filter_menu = None;
                        this.achievements_open = true;
                        this.achievement_wheel.reset(-f32::from(
                            this.achievement_rows.scroll_px_offset_for_scrollbar().y,
                        ) as f64);
                        this.wheel.reset(-f32::from(this.scroll.offset().y) as f64);
                        window.focus(&this.achievement_focus, cx);
                        cx.notify();
                    })),
            );
        Some(block.child(tiles).into_any_element())
    }
    fn preview_achievement(
        &mut self,
        a: &Achievement,
        position: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.image(&a.icon, cx);
        let a = a.clone();
        let image = self.images.get(&a.icon).cloned();
        div()
            .id(SharedString::from(format!(
                "achievement-{position}-{}",
                a.id
            )))
            .flex()
            .items_start()
            .min_w_0()
            .child(achievement_image(&a, image.clone(), 2.7))
            .tooltip_show_delay(millis(250))
            .tooltip(move |_, cx| {
                cx.new(|_| AchievementTooltip {
                    achievement: a.clone(),
                    image: image.clone(),
                })
                .into()
            })
    }
    fn achievement_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(stats) = self.stats.clone() else {
            return div().into_any_element();
        };
        let Some(row) = self.achievement_order.get(index).cloned() else {
            return div().into_any_element();
        };
        let item_index = match row {
            AchievementRow::SectionHeader {
                title,
                unlocked,
                total,
                is_dlc,
            } => {
                return div()
                    .px(rems(1.5))
                    .pt(if index == 0 { rems(0.2) } else { rems(0.85) })
                    .pb(rems(0.45))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.45))
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(rems(0.95))
                                    .text_color(rgb(0xd7e3dd))
                                    .truncate()
                                    .child(title),
                            )
                            .when(is_dlc, |d| {
                                d.child(
                                    div()
                                        .px(rems(0.4))
                                        .py(rems(0.08))
                                        .rounded_full()
                                        .bg(rgba(0xffffff16))
                                        .text_size(rems(0.75))
                                        .text_color(rgb(0xb4c0ba))
                                        .child("DLC"),
                                )
                            }),
                    )
                    .child(muted(format!("{unlocked} / {total}")))
                    .into_any_element();
            }
            AchievementRow::HiddenToggle(count) => {
                return div()
                    .px(rems(1.25))
                    .pb(rems(0.75))
                    .child(
                        text_button(
                            "hidden-achievements",
                            format!("{count} hidden achievements"),
                        )
                        .child(icon(if self.hidden_achievements_expanded {
                            "collapse"
                        } else {
                            "next"
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.hidden_achievements_expanded = !this.hidden_achievements_expanded;
                            this.set_stats(stats.clone(), cx);
                        })),
                    )
                    .into_any_element();
            }
            AchievementRow::Item(i) => i,
        };
        let Some(a) = stats.achievements.get(item_index) else {
            return div().into_any_element();
        };
        self.image(&a.icon, cx);
        div()
            .id(("achievement-row", index))
            .px(rems(1.25))
            .pb(rems(0.75))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(rems(1.))
                    .p(rems(1.))
                    .rounded(rems(1.))
                    .bg(rgba(0xffffff0c))
                    .child(achievement_image(a, self.images.get(&a.icon).cloned(), 3.5))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.15))
                            .child(paragraph(a.name.clone()).font_weight(FontWeight::SEMIBOLD))
                            .when_some(a.description_text(), |d, text| {
                                d.child(review_paragraph(text.to_owned()))
                            })
                            .child(rarity_line(a))
                            .when(!a.unlocked && a.progress.is_some(), |d| {
                                d.child(
                                    div()
                                        .h(rems(0.3))
                                        .w_full()
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(rgba(0xffffff18))
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(a.completion() as f32))
                                                .bg(rgb(0x91d8b2)),
                                        ),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn scroll_achievements(
        &mut self,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .achievement_rows
            .viewport_bounds()
            .contains(&event.position)
        {
            cx.stop_propagation();
            return;
        }
        let position = -f32::from(self.achievement_rows.scroll_px_offset_for_scrollbar().y) as f64;
        let ScrollDelta::Lines(lines) = event.delta else {
            self.achievement_wheel.reset(position);
            return;
        };
        if lines.y == 0. || event.modifiers.control {
            return;
        }
        cx.stop_propagation();
        if !self.achievement_wheel.active() {
            self.achievement_wheel.reset(position);
        }
        let max = f32::from(self.achievement_rows.max_offset_for_scrollbar().y) as f64;
        self.achievement_wheel.push(
            -lines.y as f64 * f32::from(window.rem_size()) as f64 * 2.5,
            Instant::now(),
            max,
        );
        self.animate_achievements(window, cx);
    }
    fn animate_achievements(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.achievements_open
            || !self.achievement_wheel.active()
            || self.achievement_frame_pending
        {
            return;
        }
        self.achievement_frame_pending = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.achievement_frame_pending = false;
            if !this.achievements_open || !this.achievement_wheel.active() {
                return;
            }
            let position = this.achievement_wheel.sample(Instant::now());
            let offset = -window.pixel_snap(px(position as f32));
            this.achievement_rows
                .set_offset_from_scrollbar(point(px(0.), offset));
            cx.notify();
            this.animate_achievements(window, cx);
        });
    }
    pub(super) fn achievements_popup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.achievements_open {
            return div().into_any_element();
        }
        let Some(stats) = self.stats.clone() else {
            return div().into_any_element();
        };
        let owner = cx.weak_entity();
        let total = stats.total.unwrap_or(stats.achievements.len());
        let unlocked = stats
            .unlocked_count
            .unwrap_or_else(|| stats.achievements.iter().filter(|a| a.unlocked).count())
            .min(total);
        let rows = list(self.achievement_rows.clone(), move |row, _, cx| {
            owner
                .update(cx, |this, cx| this.achievement_row(row, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
        .size_full();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000070))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_achievements(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                panel()
                    .id("achievements-popup")
                    .track_focus(&self.achievement_focus)
                    .w(rems(47.))
                    .max_w(relative(0.9))
                    .h(relative(0.78))
                    .max_h(rems(48.))
                    .p_0()
                    .gap(rems(0.75))
                    .bg(rgba(0x181818f2))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(|this, _: &crate::ClearSearch, window, cx| {
                        this.close_achievements(window, cx);
                        cx.stop_propagation();
                    }))
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        if e.keystroke.key == "escape" {
                            this.close_achievements(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(rems(1.5))
                            .pt(rems(1.25))
                            .flex_none()
                            .child(heading("Achievements"))
                            .child(
                                action_button("close-achievements", "close", "Close achievements")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_achievements(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px(rems(1.5))
                            .pb(rems(0.25))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(rems(0.6))
                            .child(muted(format!(
                                "{unlocked} / {total} unlocked ({:.0}%)",
                                if total > 0 {
                                    unlocked as f64 / total as f64 * 100.
                                } else {
                                    0.
                                }
                            )))
                            .child(
                                div()
                                    .h(rems(0.4))
                                    .w_full()
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(rgba(0xffffff20))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .w(relative(if total > 0 {
                                                unlocked as f32 / total as f32
                                            } else {
                                                0.
                                            }))
                                            .bg(rgb(0xf3ce68)),
                                    ),
                            ),
                    )
                    .when(stats.partial, |d| {
                        d.child(
                            muted(format!(
                                "Cached achievements · {} of {}",
                                stats.achievements.len(),
                                stats.total.unwrap_or(stats.achievements.len())
                            ))
                            .px(rems(1.5)),
                        )
                    })
                    .child(div().flex_1().min_h_0().child(rows)),
            )
            .into_any_element()
    }

    fn playtime_bubble(&self, seconds: u64, cx: &mut Context<Self>) -> AnyElement {
        bubble()
            .id("playtime-bubble")
            .self_start()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(BUBBLE_HOVER_BACKGROUND)))
            .child(hours(seconds))
            .when(!self.playtime_open, |d| {
                d.tooltip(|_, cx| cx.new(|_| Tooltip("Session history".into())).into())
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_playtime(window, cx);
            }))
            .into_any_element()
    }

    pub(super) fn playtime_popup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.playtime_open {
            return div().into_any_element();
        }
        let history = self
            .playtime_history
            .clone()
            .unwrap_or_else(|| self.backend.game_session_history(&self.game.key, 30));
        let store_seconds = self.stats.as_ref().and_then(|s| s.playtime_seconds);
        let effective_total = store_seconds.unwrap_or(0).max(history.total_seconds);
        let year = raesir_backend::game_sessions::date_year(today_utc());
        let beaten = self.backend.is_beaten(year, &self.game.key);
        let sparkline = playtime_sparkline(&history);

        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000070))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_playtime(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                panel()
                    .id("playtime-popup")
                    .track_focus(&self.playtime_focus)
                    .w(rems(38.))
                    .max_w(relative(0.9))
                    .max_h(relative(0.8))
                    .p_0()
                    .gap(rems(0.85))
                    .bg(rgba(0x181818f2))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(|this, _: &crate::ClearSearch, window, cx| {
                        this.close_playtime(window, cx);
                        cx.stop_propagation();
                    }))
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        if e.keystroke.key == "escape" {
                            this.close_playtime(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.75))
                            .px(rems(1.5))
                            .pt(rems(1.25))
                            .flex_none()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.1))
                                    .child(heading("Playtime"))
                                    .child(muted(self.game.title.clone()).text_ellipsis()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.5))
                                    .flex_none()
                                    .child(
                                        div()
                                            .id("toggle-game-beaten")
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.35))
                                            .px(rems(0.75))
                                            .py(rems(0.4))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .text_size(rems(0.95))
                                            .bg(if beaten {
                                                rgba(0x9ff4bc29)
                                            } else {
                                                rgba(0xffffff12)
                                            })
                                            .text_color(if beaten {
                                                rgb(0x9ff4bc)
                                            } else {
                                                rgb(0xd8e6df)
                                            })
                                            .hover(|s| {
                                                s.bg(if beaten {
                                                    rgba(0x9ff4bc38)
                                                } else {
                                                    rgba(0xffffff20)
                                                })
                                            })
                                            .when(beaten, |d| {
                                                d.child(
                                                    icon("check")
                                                        .size(rems(0.95))
                                                        .text_color(rgb(0x9ff4bc)),
                                                )
                                            })
                                            .child(if beaten {
                                                format!("Beaten in {year}")
                                            } else {
                                                format!("Mark beaten ({year})")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.backend
                                                    .toggle_beaten_game(year, &this.game.key);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("close-playtime", "close", "Close playtime")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.close_playtime(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px(rems(1.5))
                            .flex()
                            .gap(rems(0.55))
                            .flex_none()
                            .child(playtime_metric(
                                "Total",
                                format_hours(effective_total),
                                (history.total_seconds > 0
                                    && effective_total > history.total_seconds)
                                    .then(|| format!("{} local", format_duration(history.total_seconds))),
                            ))
                            .child(playtime_metric(
                                "Sessions",
                                history.session_count.to_string(),
                                None,
                            ))
                            .child(playtime_metric(
                                "Average",
                                if history.average_session_seconds > 0 {
                                    format_duration(history.average_session_seconds)
                                } else {
                                    "—".into()
                                },
                                None,
                            ))
                            .child(playtime_metric(
                                "Longest",
                                if history.longest_session_seconds > 0 {
                                    format_duration(history.longest_session_seconds)
                                } else {
                                    "—".into()
                                },
                                None,
                            )),
                    )
                    .child(div().px(rems(1.5)).flex_none().child(sparkline))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px(rems(1.5))
                            .pb(rems(1.25))
                            .flex()
                            .flex_col()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_none()
                                    .child(
                                        div()
                                            .text_size(rems(0.95))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xc8dad1))
                                            .child("Recent sessions"),
                                    )
                                    .when(history.session_count > 0, |d| {
                                        d.child(muted(format!(
                                            "Showing {} of {}",
                                            history.recent_sessions.len(),
                                            history.session_count
                                        )))
                                    }),
                            )
                            .child(if history.recent_sessions.is_empty() {
                                div()
                                    .p(rems(1.))
                                    .rounded(rems(0.9))
                                    .bg(rgba(0xffffff0c))
                                    .child(muted(
                                        "No local sessions recorded yet. Sessions launched through Raesir will appear here.",
                                    ))
                                    .into_any_element()
                            } else {
                                div()
                                    .id("playtime-sessions-list")
                                    .flex_1()
                                    .min_h_0()
                                    .max_h(rems(18.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.playtime_scroll)
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.45))
                                            .children(history.recent_sessions.into_iter().map(
                                                |session| {
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(rems(0.75))
                                                        .px(rems(0.9))
                                                        .py(rems(0.6))
                                                        .rounded(rems(0.75))
                                                        .bg(rgba(0xffffff0c))
                                                        .child(
                                                            div()
                                                                .text_size(rems(0.95))
                                                                .text_color(rgb(0xdbe8e1))
                                                                .child(format_session_timestamp(
                                                                    session.started_at,
                                                                    session.ended_at,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .text_size(rems(0.95))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(0x9ff4bc))
                                                                .child(format_duration(
                                                                    session.duration_seconds,
                                                                )),
                                                        )
                                                },
                                            )),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
            .into_any_element()
    }
}

fn playtime_metric(label: &'static str, value: String, sublabel: Option<String>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .px(rems(0.75))
        .py(rems(0.6))
        .rounded(rems(0.85))
        .bg(rgba(0xffffff0c))
        .flex()
        .flex_col()
        .gap(rems(0.1))
        .child(
            div()
                .text_size(rems(0.8))
                .text_color(rgb(0xaabdb4))
                .child(label),
        )
        .child(
            div()
                .text_size(rems(1.1))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xf0f8f3))
                .child(value),
        )
        .when_some(sublabel, |d, text| {
            d.child(
                div()
                    .text_size(rems(0.75))
                    .text_color(rgb(0x8fa69b))
                    .child(text),
            )
        })
}

fn playtime_sparkline(history: &GameSessionHistory) -> Div {
    let max_seconds = history
        .daily_breakdown
        .iter()
        .map(|b| b.seconds)
        .max()
        .unwrap_or(0);
    let peak = history
        .daily_breakdown
        .iter()
        .filter(|b| b.seconds > 0)
        .max_by_key(|b| b.seconds)
        .map(|b| format!("Peak {} ({})", b.detail_label, format_duration(b.seconds)));
    let axis_start = history
        .daily_breakdown
        .first()
        .map(|b| b.label.clone())
        .unwrap_or_default();
    let axis_mid = history
        .daily_breakdown
        .get(6)
        .map(|b| b.label.clone())
        .unwrap_or_default();
    let axis_end = history
        .daily_breakdown
        .last()
        .map(|b| b.label.clone())
        .unwrap_or_default();

    div()
        .w_full()
        .p(rems(0.85))
        .rounded(rems(0.95))
        .bg(rgba(0xffffff0c))
        .flex()
        .flex_col()
        .gap(rems(0.5))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(rems(0.9))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xc8dad1))
                        .child("Last 14 days"),
                )
                .when_some(peak, |d, text| {
                    d.child(
                        div()
                            .text_size(rems(0.8))
                            .text_color(rgb(0xaabdb4))
                            .child(text),
                    )
                }),
        )
        .child(
            div()
                .w_full()
                .h(rems(4.2))
                .flex()
                .items_end()
                .gap(rems(0.25))
                .children(history.daily_breakdown.iter().enumerate().map(|(idx, bucket)| {
                    let ratio = if max_seconds > 0 {
                        bucket.seconds as f32 / max_seconds as f32
                    } else {
                        0.
                    };
                    let tip = if bucket.seconds > 0 {
                        format!("{} · {}", bucket.detail_label, format_duration(bucket.seconds))
                    } else {
                        format!("{} · No play", bucket.detail_label)
                    };
                    let bar_color = if bucket.seconds == 0 {
                        rgba(0xffffff18)
                    } else if bucket.is_current {
                        rgba(0x9ff4bcff)
                    } else {
                        rgba(0x9ff4bcaa)
                    };
                    div()
                        .id(("playtime-day-bar", idx))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_end()
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .child(
                            div()
                                .w_full()
                                .rounded(rems(0.2))
                                .bg(bar_color)
                                .when(bucket.seconds == 0, |d| d.h(px(3.)))
                                .when(bucket.seconds > 0, |d| d.h(relative(ratio.max(0.12)))),
                        )
                })),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .text_size(rems(0.75))
                .text_color(rgb(0x8fa69b))
                .child(axis_start)
                .child(axis_mid)
                .child(axis_end),
        )
}

#[cfg(test)]
mod tests {
    use super::{AchievementRow, build_achievement_rows, status};
    use raesir_backend::player_stats::{Achievement, AchievementGroup, PlayerStats, TrophyGrade};

    fn ach(id: &str, unlocked: bool, group: Option<&str>) -> Achievement {
        Achievement {
            id: id.into(),
            name: id.into(),
            unlocked,
            group: group.map(str::to_owned),
            ..Default::default()
        }
    }

    #[test]
    fn flat_list_when_zero_or_single_group_and_sectioned_when_multiple_groups() {
        let flat = PlayerStats {
            achievements: vec![ach("a", true, None), ach("b", false, None)],
            ..Default::default()
        };
        let rows = build_achievement_rows(&flat, false);
        assert!(rows.iter().all(|r| matches!(r, AchievementRow::Item(_))));
        assert_eq!(rows.len(), 2);

        let grouped = PlayerStats {
            groups: vec![
                AchievementGroup {
                    id: "000".into(),
                    name: "Base Game".into(),
                    order: Some(0),
                    dlc_app_id: None,
                    archived: false,
                },
                AchievementGroup {
                    id: "001".into(),
                    name: "Expansion".into(),
                    order: Some(1),
                    dlc_app_id: Some(999),
                    archived: false,
                },
            ],
            achievements: vec![
                ach("base_1", true, Some("000")),
                ach("dlc_1", false, Some("001")),
                Achievement {
                    hidden: true,
                    ..ach("secret", false, Some("001"))
                },
            ],
            ..Default::default()
        };
        let collapsed = build_achievement_rows(&grouped, false);
        assert_eq!(
            collapsed,
            vec![
                AchievementRow::SectionHeader {
                    title: "Base Game".into(),
                    unlocked: 1,
                    total: 1,
                    is_dlc: false,
                },
                AchievementRow::Item(0),
                AchievementRow::SectionHeader {
                    title: "Expansion".into(),
                    unlocked: 0,
                    total: 1,
                    is_dlc: true,
                },
                AchievementRow::Item(1),
                AchievementRow::HiddenToggle(1),
            ]
        );
        let expanded = build_achievement_rows(&grouped, true);
        assert_eq!(expanded.last(), Some(&AchievementRow::Item(2)));
    }

    #[test]
    fn status_line_formats_grade_points_and_hardcore() {
        let mut a = ach("t1", true, None);
        a.grade = Some(TrophyGrade::Platinum);
        a.points = Some(25);
        a.hardcore = true;
        let line = status(&a);
        assert!(line.contains("Platinum"));
        assert!(line.contains("25 pts"));
        assert!(line.contains("Hardcore"));
    }
}
