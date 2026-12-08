use crate::{
    gamepad::{GlyphFamily, Pad},
    header::pill,
};
use gpui::{prelude::*, *};

pub const FOCUS_ACCENT: u32 = 0x9ff4bc;
pub const FOCUS_BG: u32 = 0x9ff4bc24;

pub fn glyph_badge(family: GlyphFamily, pad: Pad) -> Div {
    let label = family.button_label(pad);
    let (bg, fg) = match pad {
        Pad::A => (rgba(0x9ff4bcdd), rgb(0x16261d)),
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
        .h(rems(1.45))
        .when(wide, |d| d.px(rems(0.45)).rounded(rems(0.45)))
        .when(!wide, |d| d.w(rems(1.45)).rounded_full())
        .bg(bg)
        .text_color(fg)
        .text_size(rems(0.8))
        .font_weight(FontWeight::BOLD)
        .child(label)
}

pub fn hint_pill(family: GlyphFamily, hints: &[(Pad, &str)]) -> Div {
    div()
        .absolute()
        .bottom(rems(1.1))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            pill()
                .px(rems(0.95))
                .py(rems(0.42))
                .gap(rems(0.9))
                .shadow_lg()
                .children(hints.iter().map(|&(pad, action)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.4))
                        .child(glyph_badge(family, pad))
                        .child(
                            div()
                                .text_size(rems(0.92))
                                .text_color(rgb(0xe3eee8))
                                .child(action.to_owned()),
                        )
                })),
        )
}
