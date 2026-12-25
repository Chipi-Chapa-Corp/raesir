use crate::{
    header::{self, pill},
    icons::icon,
    theme,
};
use gpui::{prelude::*, *};

pub(crate) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button_base(id, label)
        .rounded_full()
        .text_color(rgb(theme::TEXT_PRIMARY))
        .hover(|s| s.bg(rgba(theme::HOVER_WASH)).text_color(rgb(theme::TEXT_HI)))
}

pub(crate) fn text_button_base(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .min_h(rems(2.65))
        .flex()
        .items_center()
        .gap(rems(0.5))
        .px(rems(1.))
        .py(rems(0.55))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button_base(id, label)
        .justify_center()
        .rounded_full()
        .bg(rgba(theme::PRIMARY))
        .text_color(rgb(theme::ON_PRIMARY))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.bg(rgba(theme::PRIMARY_HOVER)))
}

pub(crate) fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button(id, label)
        .justify_center()
        .bg(rgba(theme::INK_SUBTLE))
}

pub(crate) fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button_base(id, label)
        .justify_center()
        .rounded_full()
        .bg(rgba(theme::DANGER_SOFT))
        .text_color(rgb(theme::DANGER))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(rgba(theme::DANGER_HOVER)))
}

pub(crate) fn favorite_icon(favorite: bool) -> Svg {
    if favorite {
        icon("star").text_color(rgb(theme::FAVORITE))
    } else {
        icon("star-empty").text_color(rgb(theme::TEXT_DIM))
    }
}

pub(crate) fn segmented() -> Div {
    pill()
        .flex_none()
        .items_stretch()
        .min_h(rems(header::BAR_HEIGHT))
        .p(rems(0.3))
}

pub(crate) fn segmented_with_bumpers(
    family: Option<crate::gamepad::GlyphFamily>,
    items: impl IntoIterator<Item = impl IntoElement>,
) -> Div {
    segmented()
        .when_some(family, |d, fam| {
            d.child(
                crate::console::glyphs::glyph_badge(fam, crate::gamepad::Pad::LB)
                    .ml(rems(0.35))
                    .mr(rems(0.3)),
            )
        })
        .children(items)
        .when_some(family, |d, fam| {
            d.child(
                crate::console::glyphs::glyph_badge(fam, crate::gamepad::Pad::RB)
                    .ml(rems(0.3))
                    .mr(rems(0.35)),
            )
        })
}

pub(crate) fn segment_base(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(rems(0.4))
        .px(rems(0.85))
        .py(rems(0.38))
        .rounded_full()
        .cursor_pointer()
        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
        .child(label.into())
}

pub(crate) fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    segment_base(id, label)
        .text_color(rgb(if selected {
            theme::TEXT_HI
        } else {
            theme::TEXT_MID
        }))
        .when(selected, |d| {
            d.bg(rgba(theme::SELECTED))
                .font_weight(FontWeight::MEDIUM)
        })
        .hover(move |s| {
            s.bg(rgba(if selected {
                theme::SELECTED_HOVER
            } else {
                theme::HOVER_WASH
            }))
            .text_color(rgb(theme::TEXT_HI))
        })
}

pub(crate) fn choice_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    segment(id, label, selected).when(!selected, |d| d.bg(rgba(theme::INK_ELEVATED)))
}

pub(crate) fn segment_row(segments: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(rems(0.2))
        .children(segments)
}

pub(crate) fn popover_layer(
    origin: Point<Pixels>,
    panel: impl IntoElement,
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_any_mouse_down(dismiss),
        )
        .child(
            anchored()
                .position(origin)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
}
