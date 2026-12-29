use crate::{
    gamepad::{GlyphFamily, Pad},
    header::pill,
};
use gpui::{prelude::*, *};

pub fn glyph_badge(family: GlyphFamily, pad: Pad) -> Div {
    render_glyph(family, pad, false)
}

pub fn glyph_badge_compact(family: GlyphFamily, pad: Pad) -> Div {
    render_glyph(family, pad, true)
}

pub fn modal_close_button(
    id: impl Into<ElementId>,
    console_mode: bool,
    family: GlyphFamily,
) -> Stateful<Div> {
    if console_mode {
        div()
            .id(id)
            .cursor_pointer()
            .child(glyph_badge(family, Pad::B))
    } else {
        crate::header::button(id, "close", false)
    }
}

fn render_glyph(family: GlyphFamily, pad: Pad, compact: bool) -> Div {
    let label = family.button_label(pad);
    let bg = rgba(0xffffff20);
    let fg = rgb(0xf0f8f3);
    let border = rgba(0xffffff2c);
    let text_sz = rems(crate::CARD_TITLE_FONT_SIZE);
    let base = div()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .self_center()
        .bg(bg)
        .text_color(fg)
        .text_size(text_sz)
        .font_weight(FontWeight::BOLD);

    let (h_sh, px_sh, h_face) = if compact {
        (1.38, 0.42, 1.45)
    } else {
        (1.6, 0.55, 1.65)
    };

    match pad {
        Pad::LB => base
            .h(rems(h_sh))
            .px(rems(px_sh))
            .rounded_tl(rems(0.85))
            .rounded_tr(rems(0.28))
            .rounded_bl(rems(0.32))
            .rounded_br(rems(0.32))
            .border_1()
            .border_color(border)
            .child(label),
        Pad::RB => base
            .h(rems(h_sh))
            .px(rems(px_sh))
            .rounded_tl(rems(0.28))
            .rounded_tr(rems(0.85))
            .rounded_bl(rems(0.32))
            .rounded_br(rems(0.32))
            .border_1()
            .border_color(border)
            .child(label),
        Pad::LT => base
            .h(rems(h_sh))
            .px(rems(px_sh))
            .rounded_tl(rems(0.32))
            .rounded_tr(rems(0.32))
            .rounded_bl(rems(0.85))
            .rounded_br(rems(0.28))
            .border_1()
            .border_color(border)
            .child(label),
        Pad::RT => base
            .h(rems(h_sh))
            .px(rems(px_sh))
            .rounded_tl(rems(0.32))
            .rounded_tr(rems(0.32))
            .rounded_bl(rems(0.28))
            .rounded_br(rems(0.85))
            .border_1()
            .border_color(border)
            .child(label),
        Pad::Start => base
            .size(rems(h_face))
            .rounded_full()
            .border_1()
            .border_color(rgba(0xffffff22))
            .child(
                crate::icons::icon("menu-lines")
                    .size(rems(if compact { 0.85 } else { 0.95 }))
                    .text_color(fg),
            ),
        Pad::Select => base
            .size(rems(h_face))
            .rounded_full()
            .border_1()
            .border_color(rgba(0xffffff22))
            .child(
                crate::icons::icon("achievement-more")
                    .size(rems(if compact { 0.9 } else { 1.0 }))
                    .text_color(fg),
            ),
        _ => {
            let wide = label.chars().count() > 1;
            base.h(rems(h_face))
                .border_1()
                .border_color(rgba(0xffffff22))
                .when(wide, |d| d.px(rems(px_sh)).rounded(rems(0.45)))
                .when(!wide, |d| d.w(rems(h_face)).rounded_full())
                .child(label)
        }
    }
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
