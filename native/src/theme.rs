use gpui::{prelude::*, *};

pub const INK_BG: u32 = 0x1b1d1fe0;
pub const INK_ELEVATED: u32 = 0xffffff14;
pub const INK_SUBTLE: u32 = 0xffffff1a;
pub const INK_TRACK: u32 = 0xffffff24;

pub const TEXT_HI: u32 = 0xf0f8f3;
pub const TEXT_PRIMARY: u32 = 0xe8f0ec;
pub const TEXT_MID: u32 = 0xbac8c1;
pub const TEXT_DIM: u32 = 0x9eb0a7;

pub const ACCENT: u32 = 0xd88876;
pub const ACCENT_HI: u32 = 0xe69f8e;
pub const ACCENT_SOFT: u32 = 0xd8887624;
pub const ACCENT_HOVER: u32 = 0xd8887638;
pub const ACCENT_GLOW: u32 = 0xd8887644;

pub const PRIMARY: u32 = 0xdcece4f2;
pub const PRIMARY_HOVER: u32 = 0xf0f8f3ff;
pub const ON_PRIMARY: u32 = 0x181c1a;

pub const SELECTED: u32 = 0xffffff28;
pub const SELECTED_HOVER: u32 = 0xffffff34;
pub const FOCUSED: u32 = 0xffffff33;
pub const FOCUS_RING: u32 = 0xd88876cc;
pub const FAVORITE: u32 = 0xf6d48b;

pub const WARNING: u32 = 0xf2be68;
pub const DANGER: u32 = 0xe2727a;
pub const DANGER_SOFT: u32 = 0xe2727a24;
pub const DANGER_HOVER: u32 = 0xe2727a38;

pub const SCRIM: u32 = 0x00000066;
pub const BAR_BG: u32 = 0x1f1f1fa6;
pub const BAR_BG_ACTIVE: u32 = 0x303030d9;
pub const HOVER_WASH: u32 = 0xffffff1a;
pub const HAIRLINE: u32 = 0xffffff16;
pub const HAIRLINE_FADE: u32 = 0xffffff04;
pub const INPUT_UNDERLINE: u32 = 0xffffff28;

pub fn floating_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0x00000066).into(),
            offset: point(px(0.), px(10.)),
            blur_radius: px(28.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x00000088).into(),
            offset: point(px(0.), px(22.)),
            blur_radius: px(56.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

pub fn dock_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgba(0x00000055).into(),
        offset: point(px(0.), px(6.)),
        blur_radius: px(18.),
        spread_radius: px(0.),
        inset: false,
    }]
}

pub fn accent_glow(blur: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgba(ACCENT_GLOW).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }]
}

pub fn focus_ring<E: Styled>(element: E) -> E {
    element.ring(px(2.)).ring_color(rgba(FOCUS_RING))
}

pub fn accent_dot(size_rems: f32) -> Div {
    div()
        .size(rems(size_rems))
        .flex_none()
        .rounded_full()
        .bg(rgb(ACCENT))
        .shadow(accent_glow(8.))
}

pub fn hairline() -> Div {
    div().w_full().h(px(1.)).bg(linear_gradient(
        90.,
        linear_color_stop(rgba(HAIRLINE), 0.),
        linear_color_stop(rgba(HAIRLINE_FADE), 1.),
    ))
}

pub fn ink_panel() -> Div {
    div()
        .occlude()
        .bg(rgba(INK_BG))
        .text_color(rgb(TEXT_PRIMARY))
        .border_1()
        .border_color(rgba(HAIRLINE))
        .shadow(floating_shadow())
        .when(std::env::var_os("RAESIR_NO_BLUR").is_none(), |d| {
            d.backdrop_blur(px(16.))
        })
}

pub fn ink_popover() -> Div {
    ink_panel()
}

pub fn filament_switch(enabled: bool, show_label: bool) -> Div {
    let knob = div()
        .size(rems(1.15))
        .rounded_full()
        .bg(if enabled {
            rgb(ACCENT)
        } else {
            rgb(0x98a8a0)
        })
        .when(enabled, |d| d.shadow(accent_glow(8.)));

    let track = div()
        .w(rems(2.35))
        .h(rems(0.95))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .when(enabled, |d| d.justify_end().bg(rgba(ACCENT_SOFT)))
        .when(!enabled, |d| d.justify_start().bg(rgba(INK_TRACK)))
        .child(knob);

    if show_label {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rems(0.65))
            .child(
                div()
                    .w(rems(2.2))
                    .text_right()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if enabled {
                        rgb(ACCENT)
                    } else {
                        rgb(TEXT_DIM)
                    })
                    .child(if enabled { "On" } else { "Off" }),
            )
            .child(track)
    } else {
        track
    }
}
