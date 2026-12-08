use crate::{
    CARD_TITLE_FONT_SIZE, CARD_TITLE_HEIGHT, CARD_TITLE_OVERLAP,
    views::tilt::{TiltSample, WarpedCard},
};
use gpui::{prelude::*, *};
use std::sync::Arc;

const HOVER_GROUP: &str = "artwork-card";

pub(crate) struct CardGrid {
    pub columns: usize,
    pub width: f32,
    pub row_height: f32,
}

impl CardGrid {
    pub fn new(
        viewport: f32,
        zoom: f32,
        target_width: f32,
        min_columns: usize,
        ratio: f32,
        show_title: bool,
    ) -> Self {
        let columns =
            (((viewport - zoom * 3.) / (zoom * target_width)).floor() as usize).max(min_columns);
        let width = (viewport - zoom * (3. + 1.25 * (columns - 1) as f32)) / columns as f32;
        Self {
            columns,
            width,
            row_height: (card_height(width, ratio, zoom, show_title) + zoom * 1.15).ceil(),
        }
    }
}

fn card_height(width: f32, ratio: f32, zoom: f32, show_title: bool) -> f32 {
    if show_title {
        width * ratio * (1. - CARD_TITLE_OVERLAP) + zoom * CARD_TITLE_HEIGHT
    } else {
        width * ratio
    }
}

fn frame(width: f32, has_cover: bool) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .flex_col()
        .rounded(rems(0.8))
        .overflow_hidden()
        .bg(if has_cover {
            rgb(0x141414)
        } else {
            rgb(0x181818)
        })
}

fn artwork(height: f32, show_title: bool) -> Div {
    let art = div()
        .relative()
        .w_full()
        .h(px(height))
        .flex_none()
        .overflow_hidden();
    if show_title {
        art.rounded_t(rems(0.8))
    } else {
        art.rounded(rems(0.8))
    }
}

fn title_band(overlap: f32) -> Div {
    div()
        .w_full()
        .h(rems(CARD_TITLE_HEIGHT))
        .mt(px(-overlap))
        // Keep the title below the lighter part of the artwork fade.
        .pt(px(overlap / 2.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
}

pub(crate) struct ArtworkCard {
    pub width: f32,
    /// Artwork height divided by its width.
    pub ratio: f32,
    pub title: String,
    pub cover: Option<Arc<RenderImage>>,
    pub dimmed: bool,
    pub show_title: bool,
    pub tilt: Option<TiltSample>,
    pub warped: Option<WarpedCard>,
}

fn lerp_rgb(a: u32, b: u32, t: f32) -> Rgba {
    let t = t.clamp(0., 1.);
    let ch = |shift: u32| {
        let ca = ((a >> shift) & 0xff) as f32;
        let cb = ((b >> shift) & 0xff) as f32;
        (ca + (cb - ca) * t).round() as u32
    };
    rgb((ch(16) << 16) | (ch(8) << 8) | ch(0))
}

fn placeholder_content(
    placeholder_icon: &'static str,
    title: &str,
    dimmed: bool,
    color_t: Option<f32>,
) -> Div {
    let icon_color = match (dimmed, color_t) {
        (true, Some(t)) => lerp_rgb(0x777b7a, 0x9aa09e, t),
        _ => rgb(0x777b7a),
    };
    let title_color = match (dimmed, color_t) {
        (true, Some(t)) => lerp_rgb(0xb8c4bf, 0xe8f0ec, t),
        (true, None) => rgb(0xb8c4bf),
        (false, _) => rgb(0xe8f0ec),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(rems(0.9))
        .px(rems(1.1))
        .child(
            crate::icons::icon(placeholder_icon)
                .size(rems(3.2))
                .text_color(icon_color),
        )
        .child(
            div()
                .w_full()
                .h(rems(4.95))
                .min_w_0()
                .text_center()
                .whitespace_normal()
                .line_clamp(3)
                .text_ellipsis()
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(rems(1.65))
                .text_size(rems(1.3))
                .text_color(title_color)
                .when(dimmed && color_t.is_none(), |d| {
                    d.group_hover(HOVER_GROUP, |s| s.text_color(rgb(0xe8f0ec)))
                })
                .child(title_breaks(title)),
        )
}

fn title_text(title: &str, dimmed: bool, color_t: Option<f32>) -> Div {
    let color = match (dimmed, color_t) {
        (true, Some(t)) => lerp_rgb(0xa9b5b0, 0xe0eae4, t),
        (true, None) => rgb(0xa9b5b0),
        (false, _) => rgb(0xe0eae4),
    };
    div()
        .w_full()
        .min_w_0()
        .text_center()
        .whitespace_normal()
        .line_clamp(2)
        .text_ellipsis()
        .line_height(rems(1.45))
        .text_size(rems(CARD_TITLE_FONT_SIZE))
        .text_color(color)
        .when(dimmed && color_t.is_none(), |d| {
            d.group_hover(HOVER_GROUP, |s| s.text_color(rgb(0xe0eae4)))
        })
        .child(title_breaks(title))
}

impl ArtworkCard {
    pub fn height(width: f32, ratio: f32, zoom: f32, show_title: bool) -> f32 {
        card_height(width, ratio, zoom, show_title)
    }

    fn overlap(&self) -> f32 {
        if self.show_title {
            self.width * self.ratio * CARD_TITLE_OVERLAP
        } else {
            0.
        }
    }

    pub fn render(
        self,
        poster_id: impl Into<ElementId>,
        badges: Option<Div>,
        actions: Option<Div>,
        zoom: f32,
    ) -> Div {
        let has_cover = self.cover.is_some();
        let show_title_band = self.show_title && has_cover;
        let overlap = if show_title_band {
            self.overlap()
        } else {
            0.
        };
        let total_height = card_height(self.width, self.ratio, zoom, self.show_title);
        let art_height = if has_cover {
            self.width * self.ratio
        } else {
            total_height
        };
        let placeholder_icon = if self.show_title {
            "mods"
        } else {
            "game-buttons-symbolic"
        };

        if let Some(warped) = self.warped {
            let tl = warped.top_left;
            let bl = warped.bottom_left;
            let br = warped.bottom_right;
            let scale = self.tilt.map_or(1., |t| t.scale());
            let color_t = self.tilt.map_or(1., |t| t.color);
            let content_w = self.width * scale;
            let content_h = art_height * scale;
            let action_right = (self.width - br.x + zoom * 0.55).max(-warped.pad_x);
            let action_bottom = (total_height - br.y
                + zoom * 0.55
                + if show_title_band {
                    zoom * CARD_TITLE_HEIGHT * scale
                } else {
                    0.
                })
            .max(-warped.pad_y);
            return div()
                .relative()
                .w(px(self.width))
                .h(px(total_height))
                .flex_none()
                .group(HOVER_GROUP)
                .cursor_pointer()
                .child(
                    div()
                        .id(poster_id)
                        .absolute()
                        .left(px(-warped.pad_x))
                        .top(px(-warped.pad_y))
                        .w(px(self.width + warped.pad_x * 2.))
                        .h(px(total_height + warped.pad_y * 2.))
                        .child(img(warped.image).size_full()),
                )
                .when(!has_cover, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(warped.center.x - content_w * 0.5))
                            .top(px(warped.center.y - content_h * 0.5))
                            .w(px(content_w))
                            .h(px(content_h))
                            .child(placeholder_content(
                                placeholder_icon,
                                &self.title,
                                self.dimmed,
                                Some(color_t),
                            )),
                    )
                })
                .when(show_title_band, |d| {
                    let band_h = zoom * CARD_TITLE_HEIGHT;
                    let v_band = 1. - band_h / total_height;
                    let bottom_mid_x = (bl.x + br.x) * 0.5;
                    let bottom_mid_y = (bl.y + br.y) * 0.5;
                    let band_cx = warped.center.x + (bottom_mid_x - warped.center.x) * v_band;
                    let band_cy = warped.center.y + (bottom_mid_y - warped.center.y) * v_band;
                    d.child(
                        div()
                            .absolute()
                            .left(px(band_cx - self.width * 0.5))
                            .top(px(band_cy - band_h * 0.5))
                            .w(px(self.width))
                            .h(px(band_h))
                            .pt(px(overlap * 0.5))
                            .px(rems(0.65))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(title_text(&self.title, self.dimmed, Some(color_t))),
                    )
                })
                .when_some(badges, |d, badges| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(tl.x))
                            .top(px(tl.y))
                            .w(px((br.x - tl.x).max(0.)))
                            .h(px((br.y - tl.y).max(0.)))
                            .child(badges),
                    )
                })
                .when_some(actions, |d, actions| {
                    d.child(
                        actions
                            .absolute()
                            .bottom(px(action_bottom))
                            .right(px(action_right))
                            .flex()
                            .items_center()
                            .gap(rems(0.4)),
                    )
                });
        }

        let art = artwork(art_height, show_title_band)
            .id(poster_id)
            .when_some(self.cover.clone(), |d, poster| {
                let cover = |poster| {
                    let image = img(poster).size_full().object_fit(ObjectFit::Cover);
                    if show_title_band {
                        image.rounded_t(rems(0.8))
                    } else {
                        image.rounded(rems(0.8))
                    }
                };
                d.child(
                    cover(poster.clone())
                        .when(self.dimmed, |image| {
                            image
                                .grayscale(true)
                                .group_hover(HOVER_GROUP, |s| s.invisible())
                        }),
                )
                .when(self.dimmed, |d| {
                    d.child(
                        cover(poster)
                            .absolute()
                            .inset_0()
                            .invisible()
                            .group_hover(HOVER_GROUP, |s| s.visible()),
                    )
                })
            })
            .when(self.dimmed, |d| {
                let overlay = div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x020b0755), 0.75),
                        linear_color_stop(rgba(0x020b0700), 1.),
                    ))
                    .group_hover(HOVER_GROUP, |s| s.invisible());
                d.child(if show_title_band {
                    overlay.rounded_t(rems(0.8))
                } else {
                    overlay.rounded(rems(0.8))
                })
            })
            .children(badges)
            .when(!has_cover, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(placeholder_content(
                            placeholder_icon,
                            &self.title,
                            self.dimmed,
                            None,
                        )),
                )
            })
            .when_some(actions, |d, actions| {
                d.child(
                    actions
                        .absolute()
                        .bottom(px(zoom * 0.55 + overlap))
                        .right(rems(0.55))
                        .flex()
                        .items_center()
                        .gap(rems(0.4)),
                )
            });

        let card_body = frame(self.width, has_cover)
            .h(px(total_height))
            .child(art)
            .when(show_title_band, |d| {
                d.child(
                    title_band(overlap)
                        .px(rems(0.65))
                        .child(title_text(&self.title, self.dimmed, None)),
                )
            });

        div()
            .relative()
            .w(px(self.width))
            .h(px(total_height))
            .flex_none()
            .group(HOVER_GROUP)
            .cursor_pointer()
            .child(card_body)
    }

    pub fn skeleton(width: f32, ratio: f32, show_title: bool) -> Div {
        let height = width * ratio;
        frame(width, true)
            .items_center()
            .child(artwork(height, show_title).bg(rgba(0xffffff1a)))
            .when(show_title, |d| {
                d.child(
                    title_band(height * CARD_TITLE_OVERLAP).child(
                        div()
                            .w(relative(0.7))
                            .h(rems(1.1))
                            .rounded_full()
                            .bg(rgba(0xffffff1a)),
                    ),
                )
            })
    }

    pub fn shortcut(width: f32, ratio: f32, zoom: f32) -> Div {
        frame(width, true)
            .h(px(card_height(width, ratio, zoom, true)))
            .items_center()
            .justify_center()
            .gap(rems(1.))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0x303030b3)))
    }
}

// CamelCase and acronym boundaries are legal break points without adding spaces.
fn title_breaks(title: &str) -> String {
    let mut result = String::with_capacity(title.len());
    let mut chars = title.chars().peekable();
    let mut previous = None::<char>;
    while let Some(ch) = chars.next() {
        if ch.is_uppercase()
            && previous.is_some_and(|prev| {
                prev.is_lowercase()
                    || prev.is_numeric()
                    || prev.is_uppercase() && chars.peek().is_some_and(|next| next.is_lowercase())
            })
        {
            result.push('\u{200B}');
        }
        result.push(ch);
        previous = Some(ch);
    }
    result
}
