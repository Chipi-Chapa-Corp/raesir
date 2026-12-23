use crate::{Launcher, theme};
use gpui::{prelude::*, *};
use std::{f32::consts::TAU, sync::Arc, time::Duration};

pub(super) struct StatsTooltip {
    pub title: String,
    pub accent_value: Option<(String, u32)>,
    pub details: Vec<String>,
}

impl Render for StatsTooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rem = window.rem_size();
        let max_width = (rem * 24.)
            .min(window.viewport_size().width - rem)
            .max(Pixels::ZERO);
        div()
            .max_w(max_width)
            .rounded(rems(0.95))
            .px(rems(1.05))
            .py(rems(0.75))
            .bg(rgba(0x131920f0))
            .border_1()
            .border_color(rgba(0xffffff24))
            .shadow(vec![BoxShadow {
                color: rgba(0x00000099).into(),
                offset: point(px(0.), px(10.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .gap(rems(0.28))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(rems(1.))
                    .child(
                        div()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_HI))
                            .child(self.title.clone()),
                    )
                    .when_some(self.accent_value.as_ref(), |d, (val, color)| {
                        d.child(
                            div()
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(*color))
                                .child(val.clone()),
                        )
                    }),
            )
            .children(self.details.iter().map(|line| {
                div()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_MID))
                    .whitespace_normal()
                    .child(line.clone())
            }))
    }
}

pub(super) fn stats_tooltip_builder(
    title: String,
    accent_value: Option<(String, u32)>,
    details: Vec<String>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| {
        cx.new(|_| StatsTooltip {
            title: title.clone(),
            accent_value: accent_value.clone(),
            details: details.clone(),
        })
        .into()
    }
}

#[derive(Clone, Copy)]
pub(super) struct DonutSegment {
    pub fraction: f32,
    pub color: u32,
}

#[derive(Clone)]
pub(super) struct SkylineBar {
    pub label: String,
    pub value: u64,
    pub highlight: bool,
    pub peak_note: Option<String>,
    pub value_note: Option<String>,
    pub tooltip_title: String,
    pub tooltip_value: String,
    pub tooltip_details: Vec<String>,
}

fn stagger_local(delta: f32, delay_ms: u64, total_ms: u64) -> f32 {
    if total_ms == 0 || delay_ms >= total_ms {
        return 1.;
    }
    let delay_frac = delay_ms as f32 / total_ms as f32;
    ((delta - delay_frac) / (1. - delay_frac)).clamp(0., 1.)
}

pub(super) fn fullscreen_backdrop(
    blurred: Option<Arc<RenderImage>>,
    tint_top: u32,
    tint_bottom: u32,
) -> Div {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .bg(rgb(0x090c0f))
        .when_some(blurred, |d, img_data| {
            d.child(
                img(img_data)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
        })
        .child(
            div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(tint_top), 0.),
                linear_color_stop(rgba(tint_bottom), 1.),
            )),
        )
}

pub(super) fn animated_entrance(
    id: impl Into<ElementId>,
    delay_ms: u64,
    duration_ms: u64,
    slide_px: f32,
    content: impl IntoElement,
) -> impl IntoElement {
    let total_ms = delay_ms + duration_ms;
    div().child(content).with_animation(
        id,
        Animation::new(Duration::from_millis(total_ms)).with_easing(ease_out_quint()),
        move |el, delta| {
            let local = stagger_local(delta, delay_ms, total_ms);
            let offset = (1. - local) * slide_px;
            el.opacity(local).mt(px(offset))
        },
    )
}

pub(super) fn animated_count_div(
    id: impl Into<ElementId>,
    target: u64,
    delay_ms: u64,
    duration_ms: u64,
    size_rems: f32,
    line_height_rems: Option<f32>,
    color_rgb: u32,
    format: impl Fn(u64) -> String + 'static,
) -> impl IntoElement {
    let total_ms = delay_ms + duration_ms;
    div()
        .text_size(rems(size_rems))
        .when_some(line_height_rems, |d, lh| d.line_height(rems(lh)))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(color_rgb))
        .with_animation(
            id,
            Animation::new(Duration::from_millis(total_ms)).with_easing(ease_out_quint()),
            move |el, delta| {
                let local = stagger_local(delta, delay_ms, total_ms);
                let current = (target as f64 * f64::from(local)).round() as u64;
                el.child(format(current))
            },
        )
}

pub(super) fn animated_stat_figure(
    id: impl Into<ElementId>,
    target: u64,
    label: &'static str,
    accent: Option<u32>,
    delay_ms: u64,
    format: impl Fn(u64) -> String + 'static,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(0.25))
        .child(animated_count_div(
            id,
            target,
            delay_ms,
            780,
            3.4,
            Some(3.5),
            accent.unwrap_or(theme::TEXT_HI),
            format,
        ))
        .child(
            div()
                .text_size(rems(1.22))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_MID))
                .child(label),
        )
}

pub(super) fn static_stat_figure(value: String, label: &'static str, accent: Option<u32>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(0.25))
        .child(
            div()
                .text_size(rems(3.4))
                .line_height(rems(3.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(accent.unwrap_or(theme::TEXT_HI)))
                .child(value),
        )
        .child(
            div()
                .text_size(rems(1.22))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_MID))
                .child(label),
        )
}

pub(super) fn poster_art(
    image: Option<Arc<RenderImage>>,
    w_rems: f32,
    h_rems: f32,
    radius_rems: f32,
    glare_id: Option<ElementId>,
) -> Div {
    div()
        .relative()
        .w(rems(w_rems))
        .h(rems(h_rems))
        .flex_none()
        .rounded(rems(radius_rems))
        .overflow_hidden()
        .bg(rgba(0xffffff0c))
        .shadow(vec![
            BoxShadow {
                color: rgba(0x00000099).into(),
                offset: point(px(0.), px(20.)),
                blur_radius: px(46.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x00000066).into(),
                offset: point(px(0.), px(6.)),
                blur_radius: px(18.),
                spread_radius: px(0.),
                inset: false,
            },
        ])
        .when_some(image, |d, img_data| {
            d.child(
                img(img_data)
                    .size_full()
                    .rounded(rems(radius_rems))
                    .object_fit(ObjectFit::Cover),
            )
        })
        .when_some(glare_id, |d, id| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .with_animation(
                        id,
                        Animation::new(Duration::from_millis(4200)).repeat(),
                        |el, delta| {
                            el.child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, (), window, _| {
                                        paint_poster_sheen(bounds, delta, window);
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                        },
                    ),
            )
        })
}

fn paint_poster_sheen(bounds: Bounds<Pixels>, progress: f32, window: &mut Window) {
    if progress >= 0.28 || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return;
    }
    let t = progress / 0.28;
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let band = w * 0.36;
    let travel = w + h * 0.45 + band * 2.;
    let cx = ox - band + t * travel;
    let slant = h * 0.35;

    let mut path = PathBuilder::fill();
    path.move_to(point(px(cx), px(oy)));
    path.line_to(point(px(cx + band), px(oy)));
    path.line_to(point(px(cx + band - slant), px(oy + h)));
    path.line_to(point(px(cx - slant), px(oy + h)));
    path.close();
    if let Ok(built) = path.build() {
        let alpha = ((1. - (t * 2. - 1.).abs()) * 0.14).clamp(0., 0.14);
        let a_byte = (alpha * 255.) as u32;
        window.paint_path(built, rgba(0xffffff00 | a_byte));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn animated_donut_ring(
    id: impl Into<ElementId>,
    text_id: impl Into<ElementId>,
    size_rems: f32,
    thickness_px: f32,
    segments: Vec<DonutSegment>,
    center_pct: u32,
    center_label: String,
    active_idx: Option<usize>,
    active_override: Option<(u32, String)>,
) -> impl IntoElement {
    div()
        .relative()
        .size(rems(size_rems))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div().absolute().inset_0().with_animation(
                id,
                Animation::new(Duration::from_millis(860)).with_easing(ease_out_quint()),
                move |el, delta| {
                    let segs = segments.clone();
                    el.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                paint_donut(bounds, thickness_px, &segs, delta, active_idx, window);
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                },
            ),
        )
        .child(if let Some((pct, label)) = active_override {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(rems(0.1))
                .child(
                    div()
                        .text_size(rems(3.0))
                        .line_height(rems(3.1))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_HI))
                        .child(format!("{pct}%")),
                )
                .child(
                    div()
                        .text_size(rems(1.22))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MID))
                        .child(label),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(rems(0.1))
                .child(animated_count_div(
                    text_id,
                    u64::from(center_pct),
                    0,
                    860,
                    3.0,
                    Some(3.1),
                    theme::TEXT_HI,
                    |n| format!("{n}%"),
                ))
                .child(
                    div()
                        .text_size(rems(1.22))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MID))
                        .child(center_label),
                )
                .into_any_element()
        })
}

fn paint_donut(
    bounds: Bounds<Pixels>,
    thickness: f32,
    segments: &[DonutSegment],
    progress: f32,
    active_idx: Option<usize>,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let r_out = (w.min(h) * 0.5) - 6.;
    let r_in = (r_out - thickness).max(4.);
    if r_out <= r_in {
        return;
    }
    let cx = f32::from(bounds.origin.x) + w * 0.5;
    let cy = f32::from(bounds.origin.y) + h * 0.5;

    paint_arc_ring(cx, cy, r_in, r_out, 0., TAU, rgba(0xffffff16), window);

    let start_offset = -TAU * 0.25;
    let gap = if segments.len() > 1 { 0.05 } else { 0. };
    let mut cursor = start_offset;
    for (idx, seg) in segments.iter().enumerate() {
        let sweep = (seg.fraction.clamp(0., 1.) * TAU * progress - gap).max(0.);
        if sweep > 0.01 {
            let is_active = active_idx == Some(idx);
            let dimmed = active_idx.is_some() && !is_active;
            let seg_r_out = if is_active { r_out + 4. } else { r_out };
            let fill = if dimmed {
                rgba((seg.color << 8) | 0x4d)
            } else {
                rgba((seg.color << 8) | 0xff)
            };
            paint_arc_ring(
                cx,
                cy,
                r_in,
                seg_r_out,
                cursor,
                cursor + sweep,
                fill,
                window,
            );
        }
        cursor += seg.fraction.clamp(0., 1.) * TAU * progress;
    }
}

fn paint_arc_ring(
    cx: f32,
    cy: f32,
    r_in: f32,
    r_out: f32,
    a0: f32,
    a1: f32,
    color: impl Into<Background>,
    window: &mut Window,
) {
    let span = (a1 - a0).abs();
    let steps = ((span / TAU * 72.).ceil() as usize).clamp(8, 72);
    let mut path = PathBuilder::fill();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = a0 + (a1 - a0) * t;
        let p = point(px(cx + r_out * a.cos()), px(cy + r_out * a.sin()));
        if i == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    for i in (0..=steps).rev() {
        let t = i as f32 / steps as f32;
        let a = a0 + (a1 - a0) * t;
        path.line_to(point(px(cx + r_in * a.cos()), px(cy + r_in * a.sin())));
    }
    path.close();
    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn animated_skyline(
    id: impl Into<ElementId>,
    bars: Vec<SkylineBar>,
    height_rems: f32,
    accent_rgb: u32,
    hovered_bar: Option<usize>,
    entity: WeakEntity<Launcher>,
) -> impl IntoElement {
    let max_val = bars.iter().map(|b| b.value).max().unwrap_or(0);
    let labels: Vec<(usize, String, bool)> = bars
        .iter()
        .enumerate()
        .map(|(idx, b)| (idx, b.label.clone(), b.highlight))
        .collect();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(0.6))
        .child(
            div()
                .w_full()
                .h(rems(height_rems))
                .flex()
                .items_end()
                .gap(rems(0.6))
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(820)).with_easing(ease_out_quint()),
                    move |el, delta| {
                        el.children(bars.iter().enumerate().map(|(idx, bar)| {
                            let stagger = (idx as f32 * 0.032).min(0.32);
                            let local = ((delta - stagger) / (1. - stagger)).clamp(0., 1.);
                            let ratio = if max_val > 0 && bar.value > 0 {
                                (bar.value as f32 / max_val as f32).max(0.08) * local
                            } else {
                                0.
                            };
                            let is_hovered = hovered_bar == Some(idx);
                            let any_hovered = hovered_bar.is_some();
                            let note_to_show = if is_hovered {
                                bar.value_note.as_ref().or(bar.peak_note.as_ref())
                            } else if !any_hovered && bar.highlight {
                                bar.peak_note.as_ref()
                            } else {
                                None
                            };
                            let bar_fill = if bar.value == 0 {
                                if is_hovered {
                                    rgba(0xffffff2c)
                                } else {
                                    rgba(0xffffff14)
                                }
                            } else if is_hovered {
                                rgb(accent_rgb)
                            } else if any_hovered {
                                rgba((accent_rgb << 8) | 0x42)
                            } else if bar.highlight {
                                rgb(accent_rgb)
                            } else {
                                rgba((accent_rgb << 8) | 0x62)
                            };
                            let weak = entity.clone();
                            let tip_title = bar.tooltip_title.clone();
                            let tip_val = (!bar.tooltip_value.is_empty())
                                .then(|| (bar.tooltip_value.clone(), accent_rgb));
                            let tip_details = bar.tooltip_details.clone();
                            div()
                                .id(("sky-bar-col", idx))
                                .flex_1()
                                .h_full()
                                .flex()
                                .flex_col()
                                .justify_end()
                                .items_center()
                                .gap(rems(0.35))
                                .on_hover(move |entered, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        if let Some(state) = this.stats_modal.as_mut() {
                                            if *entered {
                                                state.hovered_bar = Some(idx);
                                            } else if state.hovered_bar == Some(idx) {
                                                state.hovered_bar = None;
                                            }
                                            cx.notify();
                                        }
                                    });
                                })
                                .when(!tip_title.is_empty(), |d| {
                                    d.tooltip(stats_tooltip_builder(tip_title, tip_val, tip_details))
                                })
                                .child(
                                    div()
                                        .h(rems(1.4))
                                        .flex()
                                        .items_end()
                                        .justify_center()
                                        .when_some(note_to_show, |d, note| {
                                            d.child(
                                                div()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(if is_hovered {
                                                        rgb(theme::TEXT_HI)
                                                    } else {
                                                        rgb(accent_rgb)
                                                    })
                                                    .whitespace_nowrap()
                                                    .opacity(local)
                                                    .child(note.clone()),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .items_end()
                                        .child(
                                            div()
                                                .w_full()
                                                .rounded_t(rems(0.75))
                                                .rounded_b(rems(0.3))
                                                .bg(bar_fill)
                                                .when(bar.value == 0, |d| d.h(px(4.)))
                                                .when(bar.value > 0, |d| {
                                                    d.h(relative(ratio.max(0.03)))
                                                }),
                                        ),
                                )
                        }))
                    },
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .gap(rems(0.6))
                .children(labels.into_iter().map(|(idx, label, highlight)| {
                    let active = hovered_bar == Some(idx) || (hovered_bar.is_none() && highlight);
                    div()
                        .flex_1()
                        .text_center()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            rgb(theme::TEXT_HI)
                        } else {
                            rgb(theme::TEXT_MID)
                        })
                        .child(label)
                })),
        )
}

pub(super) fn animated_percentile_track(
    id: impl Into<ElementId>,
    hover_id: impl Into<ElementId>,
    label: &'static str,
    value_text: String,
    pct: u32,
    accent_rgb: u32,
    tooltip_detail: String,
) -> impl IntoElement {
    let target = (pct.min(100) as f32 / 100.).clamp(0.04, 0.98);
    let badge_text = if pct >= 50 {
        let top = 100u32.saturating_sub(pct).max(1);
        format!("Top {top}%")
    } else {
        format!("{pct}th pct")
    };
    div()
        .id(hover_id)
        .flex_1()
        .min_w_0()
        .px(rems(0.65))
        .py(rems(0.45))
        .mx(rems(-0.65))
        .rounded(rems(0.85))
        .hover(|s| s.bg(rgba(0xffffff10)))
        .tooltip(stats_tooltip_builder(
            label.to_owned(),
            Some((badge_text.clone(), accent_rgb)),
            vec![tooltip_detail],
        ))
        .flex()
        .flex_col()
        .gap(rems(0.55))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(rems(0.5))
                .child(
                    div()
                        .text_size(rems(1.2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MID))
                        .child(format!("{label} · {value_text}")),
                )
                .child(
                    div()
                        .text_size(rems(1.25))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(accent_rgb))
                        .child(badge_text),
                ),
        )
        .child(
            div()
                .w_full()
                .h(rems(0.75))
                .rounded_full()
                .bg(rgba(0xffffff16))
                .overflow_hidden()
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(860)).with_easing(ease_out_quint()),
                    move |el, delta| {
                        let w = (target * delta).clamp(0.02, 1.);
                        el.child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(w))
                                .bg(rgb(accent_rgb)),
                        )
                    },
                ),
        )
}

pub(super) fn animated_spectrum_bar(
    id: impl Into<ElementId>,
    segments: Vec<(String, u32, u32, String)>,
) -> impl IntoElement {
    let total: u32 = segments.iter().map(|(_, v, _, _)| *v).sum::<u32>().max(1);
    let legend = segments.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(0.6))
        .child(
            div()
                .w_full()
                .h(rems(0.9))
                .rounded_full()
                .overflow_hidden()
                .bg(rgba(0xffffff14))
                .flex()
                .gap(px(3.))
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(820)).with_easing(ease_out_quint()),
                    move |el, delta| {
                        el.children(
                            segments
                                .iter()
                                .enumerate()
                                .filter(|(_, (_, v, _, _))| *v > 0)
                                .map(|(idx, (label, val, color, detail))| {
                                    let frac = (*val as f32 / total as f32) * delta;
                                    div()
                                        .id(("era-seg", idx))
                                        .h_full()
                                        .w(relative(frac.max(0.01)))
                                        .bg(rgb(*color))
                                        .tooltip(stats_tooltip_builder(
                                            label.clone(),
                                            Some((format!("{val}%"), *color)),
                                            vec![detail.clone()],
                                        ))
                                }),
                        )
                    },
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(rems(1.1))
                .children(
                    legend
                        .into_iter()
                        .enumerate()
                        .filter(|(_, (_, v, _, _))| *v > 0)
                        .map(|(idx, (label, pct, color, detail))| {
                            div()
                                .id(("era-leg", idx))
                                .px(rems(0.5))
                                .py(rems(0.2))
                                .mx(rems(-0.5))
                                .rounded(rems(0.6))
                                .hover(|s| s.bg(rgba(0xffffff10)))
                                .tooltip(stats_tooltip_builder(
                                    label.clone(),
                                    Some((format!("{pct}%"), color)),
                                    vec![detail],
                                ))
                                .flex()
                                .items_center()
                                .gap(rems(0.55))
                                .child(div().size(rems(0.72)).rounded_full().bg(rgb(color)))
                                .child(
                                    div()
                                        .text_size(rems(1.18))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child(format!("{label} {pct}%")),
                                )
                        }),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn animated_meter_bar(
    id: impl Into<ElementId>,
    label: String,
    value_text: String,
    ratio: f32,
    accent_rgb: u32,
    delay_ms: u64,
    compact: bool,
    tooltip: Option<(String, Option<(String, u32)>, Vec<String>)>,
) -> impl IntoElement {
    let target = ratio.clamp(0.05, 1.);
    let total_ms = delay_ms + 720;
    let label_size = if compact { 1.2 } else { 1.3 };
    let val_size = if compact {
        crate::CARD_TITLE_FONT_SIZE
    } else {
        1.2
    };
    let bar_h = if compact { 0.58 } else { 0.7 };
    let inner_gap = if compact { 0.3 } else { 0.42 };
    let anim_id: ElementId = id.into();
    let row = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(inner_gap))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(rems(0.6))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(rems(label_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_HI))
                        .child(label),
                )
                .when(!value_text.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(rems(val_size))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT_MID))
                            .child(value_text),
                    )
                }),
        )
        .child(
            div()
                .w_full()
                .h(rems(bar_h))
                .rounded_full()
                .bg(rgba(0xffffff16))
                .overflow_hidden()
                .with_animation(
                    anim_id.clone(),
                    Animation::new(Duration::from_millis(total_ms)).with_easing(ease_out_quint()),
                    move |el, delta| {
                        let local = stagger_local(delta, delay_ms, total_ms);
                        el.child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative((target * local).max(0.02)))
                                .bg(rgb(accent_rgb)),
                        )
                    },
                ),
        );

    if let Some((tip_title, tip_val, tip_details)) = tooltip {
        div()
            .id((anim_id, "hover"))
            .w_full()
            .px(rems(0.55))
            .py(rems(0.22))
            .mx(rems(-0.55))
            .rounded(rems(0.65))
            .hover(|s| s.bg(rgba(0xffffff10)))
            .tooltip(stats_tooltip_builder(tip_title, tip_val, tip_details))
            .child(row)
            .into_any_element()
    } else {
        row.into_any_element()
    }
}

pub(super) fn animated_progress_line(
    id: impl Into<ElementId>,
    ratio: f32,
    height_rems: f32,
    accent_rgb: u32,
) -> impl IntoElement {
    let target = ratio.clamp(0., 1.);
    div()
        .w_full()
        .h(rems(height_rems))
        .rounded_full()
        .bg(rgba(0xffffff16))
        .overflow_hidden()
        .with_animation(
            id,
            Animation::new(Duration::from_millis(760)).with_easing(ease_out_quint()),
            move |el, delta| {
                el.child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative((target * delta).max(0.02)))
                        .bg(rgb(accent_rgb)),
                )
            },
        )
}
