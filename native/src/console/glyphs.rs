use crate::{
    gamepad::{GlyphFamily, Pad},
    header::pill,
};
use gpui::{prelude::*, *};

pub const FOCUS_BORDER: u32 = 0xffffff55;
pub const FOCUS_BG: u32 = 0xffffff28;

pub fn glyph_badge(family: GlyphFamily, pad: Pad) -> Div {
    let label = family.button_label(pad);
    let (bg, fg) = match pad {
        Pad::A => (rgba(0xdcece4f2), rgb(0x202020)),
        Pad::B => (rgba(0xffffff26), rgb(0xf0f8f3)),
        Pad::X | Pad::Y => (rgba(0xffffff22), rgb(0xf0f8f3)),
        _ => (rgba(0xffffff1a), rgb(0xdbe8e1)),
    };
    let wide = label.chars().count() > 1;
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .h(rems(1.65))
        .when(wide, |d| d.px(rems(0.45)).rounded(rems(0.45)))
        .when(!wide, |d| d.w(rems(1.65)).rounded_full())
        .bg(bg)
        .text_color(fg)
        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
        .font_weight(FontWeight::BOLD)
        .child(label)
}

pub fn controls_pill(
    id: &'static str,
    family: GlyphFamily,
    hints: &[(Pad, &'static str)],
    height: f32,
    max_width: f32,
) -> Stateful<Div> {
    pill()
        .id(id)
        .flex_1()
        .min_w_0()
        .max_w(rems(max_width))
        .h(rems(height))
        .px(rems(0.8))
        .justify_center()
        .gap(rems(0.75))
        .overflow_hidden()
        .cursor_pointer()
        .children(hints.iter().map(|&(pad, action)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rems(0.35))
                .child(glyph_badge(family, pad))
                .child(
                    div()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .text_color(rgb(0xe3eee8))
                        .whitespace_nowrap()
                        .child(action),
                )
        }))
}
