use crate::icons::icon;
use crate::library::CompatibilityBadge;
use crate::theme;
use crate::{Launcher, STORE_NAMES, STORES};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, text_input};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, PartialEq)]
pub struct HeaderState {
    pub store: Option<usize>,
    pub visible_stores: Vec<usize>,
    pub status: u8,
    pub os: u8,
    pub access: u8,
    pub verification: Option<CompatibilityBadge>,
    pub show_verification: bool,
    pub show_drives: bool,
    pub query: String,
    pub menu: bool,
    pub filters_open: bool,
    pub stats_open: bool,
    pub friends_open: bool,
    pub friends_online: Option<usize>,
    pub friends_attention: u32,
    pub syncing: bool,
    pub downloads: Option<String>,
    pub downloads_open: bool,
    pub add_modal_open: bool,
    pub focused: Option<crate::desktop_pad::HeaderTarget>,
    pub controls_pill: Option<crate::gamepad::GlyphFamily>,
    pub zoom: f32,
    pub viewport: f32,
}

const BAR_TOP: f32 = 0.7;
const BAR_MARGIN: f32 = 1.1;
const BAR_HEIGHT: f32 = 2.9;
const PILL_PADDING: f32 = 0.25;
const BUTTON_GAP: f32 = 0.15;
pub(crate) const BUTTON_WIDTH: f32 = 2.25;
const PILL_GAP: f32 = 0.6;
const ROW_GAP: f32 = 0.5;
const MAX_SEARCH_WIDTH: f32 = 28.;

const ACCESS_CHOICES: [(&str, &str); 5] = [
    ("all", "All games"),
    ("library-symbolic", "Owned"),
    ("play-symbolic", "Available to play"),
    ("shopping-cart-symbolic", "Store"),
    ("tag-add-symbolic", "Discounts"),
];

const STATUS_CHOICES: [(&str, &str); 3] = [
    ("all", "All games"),
    ("installed", "Installed"),
    ("not-installed", "Not installed"),
];

const OS_CHOICES: [(&str, &str); 4] = [
    ("all", "All drives"),
    ("this", "Installed on this OS"),
    ("other", "Installed on another drive"),
    ("edit-copy-symbolic", "Duplicate installations"),
];

fn pill_width(buttons: usize) -> f32 {
    PILL_PADDING * 2. + buttons as f32 * BUTTON_WIDTH + (buttons - 1) as f32 * BUTTON_GAP
}

#[derive(Debug)]
struct HeaderLayout {
    rows: u8,
    search_width: f32,
    search_gap: f32,
    top_button_width: f32,
    top_gap: f32,
    queue_icon_only: bool,
}

impl HeaderState {
    pub fn show_stores(&self) -> bool {
        self.visible_stores.len() > 1
    }

    pub fn active_extra_filters(&self) -> Vec<&'static str> {
        let mut active = Vec::new();
        if let Some(store) = self.store
            && let Some(name) = STORE_NAMES.get(store)
        {
            active.push(*name);
        }
        if let Some(badge) = self.verification {
            active.push(badge.label());
        }
        if self.status != 0
            && let Some((_, label)) = STATUS_CHOICES.get(self.status as usize)
        {
            active.push(*label);
        }
        if self.os != 0
            && let Some((_, label)) = OS_CHOICES.get(self.os as usize)
        {
            active.push(*label);
        }
        active
    }

    fn layout(&self) -> HeaderLayout {
        let inner = self.viewport / self.zoom - 2. * BAR_MARGIN;
        let show_stores = self.show_stores();
        let left_buttons = ACCESS_CHOICES.len();
        let add_pill = pill_width(1);
        let left_primary = pill_width(left_buttons) + PILL_GAP + add_pill;
        let actions = pill_width(2) + PILL_GAP + pill_width(3) + PILL_GAP + pill_width(3);
        let queue_width = self.downloads.as_ref().map_or(0., |label| {
            PILL_GAP
                + if label.is_empty() {
                    2.95
                } else {
                    3.45 + label.len() as f32 * 0.73
                }
        });

        let extra_stores = if show_stores {
            pill_width(self.visible_stores.len() + 1) + PILL_GAP
        } else {
            0.
        };
        let extra_verification = if self.show_verification {
            pill_width(CompatibilityBadge::ALL.len() + 1) + PILL_GAP
        } else {
            0.
        };
        let extra_installation = pill_width(STATUS_CHOICES.len());
        let extra_drives = if self.show_drives {
            PILL_GAP + pill_width(OS_CHOICES.len())
        } else {
            0.
        };
        let extra_reset = if self.active_extra_filters().is_empty() {
            0.
        } else {
            PILL_GAP + pill_width(1)
        };
        let extra_row_width =
            extra_stores + extra_verification + extra_installation + extra_drives + extra_reset;

        let search_gap = 0.8;
        let rows = if !self.filters_open {
            1
        } else if inner >= extra_row_width {
            2
        } else {
            3
        };
        let controls = left_primary + actions + queue_width;
        let (search_width, top_button_width, top_gap, search_gap, queue_icon_only) =
            if inner >= controls + 2. * search_gap + 7. {
                let width = inner - controls - 2. * search_gap;
                (width, BUTTON_WIDTH, PILL_GAP, search_gap, false)
            } else {
                // Keep search and window controls usable at the minimum width, including at high zoom.
                let gap = 0.35;
                let queue_icon = if self.downloads.is_some() {
                    2.95 + gap
                } else {
                    0.
                };
                let actions = actions - PILL_GAP + gap + queue_icon;
                let available = inner - left_primary - actions - 2. * gap - 7.;
                let delta = (available / (left_buttons + 8).max(1) as f32).min(0.);
                (7. + available.max(0.), BUTTON_WIDTH + delta, gap, gap, true)
            };
        HeaderLayout {
            rows,
            search_width: search_width.min(MAX_SEARCH_WIDTH),
            search_gap,
            top_button_width,
            top_gap,
            queue_icon_only,
        }
    }

    pub fn bottom(&self) -> f32 {
        BAR_TOP + BAR_HEIGHT + f32::from(self.layout().rows - 1) * (pill_width(1) + ROW_GAP)
    }
}

pub struct Header {
    pub state: HeaderState,
    pub owner: WeakEntity<Launcher>,
    pub downloads_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub settings_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub search: Entity<EditableTextState>,
    pub _focus_subscriptions: [Subscription; 2],
}

pub fn pill() -> Div {
    div()
        .occlude()
        .flex()
        .items_center()
        .gap(rems(BUTTON_GAP))
        .p(rems(PILL_PADDING))
        .rounded_full()
        .bg(rgba(theme::BAR_BG))
        .text_color(rgb(theme::TEXT_PRIMARY))
        .shadow(theme::dock_shadow())
        .when(std::env::var_os("RAESIR_NO_BLUR").is_none(), |d| {
            d.backdrop_blur(px(18.))
        })
}

pub fn bar() -> Div {
    div()
        .absolute()
        .top(rems(BAR_TOP))
        .left(rems(BAR_MARGIN))
        .right(rems(BAR_MARGIN))
        .h(rems(BAR_HEIGHT))
        .flex()
        .items_start()
        .justify_between()
}

pub(crate) fn back_button(id: &'static str) -> Stateful<Div> {
    pill()
        .id(id)
        .h(rems(BAR_HEIGHT))
        .gap(rems(0.4))
        .px(rems(0.65))
        .cursor_pointer()
        .child(icon("back"))
}

pub fn spinner(id: &'static str, size: f32) -> AnyElement {
    spinner_colored(id, size, 0xf0f0f0)
}

pub fn spinner_colored(id: &'static str, size: f32, color: u32) -> AnyElement {
    icon("spinner")
        .size(rems(size))
        .text_color(rgb(color))
        .with_animation(
            id,
            Animation::new(millis(900)).repeat(),
            |icon, progress| {
                icon.with_transformation(Transformation::rotate(radians(
                    progress * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

fn sync_icon(syncing: bool, width: f32) -> AnyElement {
    let icon = svg()
        .path("sync")
        .size(rems(1.25_f32.min(width - 0.1)))
        .text_color(rgb(0xd8d8d8));
    if syncing {
        icon.with_animation(
            "sync-spin",
            Animation::new(millis(900)).repeat(),
            |icon, progress| {
                icon.with_transformation(Transformation::rotate(radians(
                    progress * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
    } else {
        icon.into_any_element()
    }
}

pub(crate) fn refresh_button(
    id: &'static str,
    label: &'static str,
    width: f32,
    syncing: bool,
) -> Stateful<Div> {
    button_tooltip(
        button_shell(id, syncing)
            .w(rems(width))
            .hover(|s| s.bg(rgba(0xffffff29)))
            .child(sync_icon(syncing, width)),
        label,
    )
}

pub(crate) fn settings_button(
    owner: WeakEntity<Launcher>,
    width: f32,
    open: bool,
    bounds: Option<Rc<Cell<Bounds<Pixels>>>>,
) -> Stateful<Div> {
    sized_button("menu", "menu", open, width)
        .aria_label("Settings")
        .on_prepaint(move |paint, _, _| {
            if let Some(bounds) = &bounds {
                bounds.set(paint.bounds);
            }
        })
        .on_click(move |_, _, cx| {
            owner
                .update(cx, |this, cx| {
                    this.menu = !this.menu;
                    cx.notify();
                })
                .ok();
        })
}

pub(crate) fn window_controls(owner: WeakEntity<Launcher>, width: f32) -> Div {
    pill()
        .child(
            sized_button("min", "minimize", false, width)
                .on_click(|_, window, _| window.minimize_window()),
        )
        .child(
            sized_button("max", "maximize", false, width)
                .on_click(|_, window, _| window.zoom_window()),
        )
        .child(
            sized_button("close", "close", false, width).on_click(move |_, window, cx| {
                owner.update(cx, |this, cx| this.close(window, cx)).ok();
            }),
        )
}

pub fn button(id: impl Into<ElementId>, name: &'static str, selected: bool) -> Stateful<Div> {
    sized_button(id, name, selected, BUTTON_WIDTH)
}

fn sized_button(
    id: impl Into<ElementId>,
    name: &'static str,
    selected: bool,
    width: f32,
) -> Stateful<Div> {
    button_shell(id, selected)
        .w(rems(width))
        .hover(|s| s.bg(rgba(0xffffff29)))
        .child(icon(name).max_w(rems(width - 0.1)).max_h(rems(width - 0.1)))
}

pub fn action_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: &'static str,
) -> Stateful<Div> {
    button_tooltip(
        item_action(id, false)
            .size(rems(2.6))
            .child(icon(name).text_color(rgb(0xf0f0f0))),
        label,
    )
}

pub(crate) fn item_action(id: impl Into<ElementId>, primary: bool) -> Stateful<Div> {
    button_shell(id, false)
        .role(Role::Button)
        .when(primary, |d| {
            d.text_color(rgb(0x202020))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .bg(rgba(0xdcece4f2))
                .hover(|s| s.bg(rgba(0xf0f8f3ff)))
        })
        .when(!primary, |d| {
            d.text_color(rgb(0xf0f0f0))
                .bg(rgba(0x1c1c1cb8))
                .hover(|s| s.bg(rgba(0x303030e6)))
        })
}

pub(crate) struct Tooltip(pub String);

impl Render for Tooltip {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let rem = window.rem_size();
        let max_width = (rem * 26.)
            .min(window.viewport_size().width - rem)
            .max(Pixels::ZERO);
        pill()
            .block()
            .rounded(rems(0.8))
            .px(rems(0.85))
            .py(rems(0.55))
            .max_w(max_width)
            .whitespace_normal()
            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
            .line_height(rems(1.45))
            .child(div().min_w_0().child(self.0.clone()))
    }
}

pub(crate) fn filter_button(
    id: impl Into<ElementId>,
    name: &'static str,
    selected: bool,
    label: &'static str,
) -> Stateful<Div> {
    button_tooltip(button(id, name, selected), label)
}

pub(crate) fn button_tooltip(button: Stateful<Div>, label: impl Into<String>) -> Stateful<Div> {
    let label = label.into();
    button
        .aria_label(label.clone())
        .tooltip_show_delay(millis(400))
        .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
}

pub fn button_shell(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(rems(BUTTON_WIDTH))
        .flex_none()
        .rounded_full()
        .cursor_pointer()
        .bg(if selected {
            rgba(0xffffff24)
        } else {
            rgba(0xffffff00)
        })
        .transitions(|t| t.bg(millis(130)))
}

impl Header {
    fn listener<F>(&self, callback: F) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
    where
        F: Fn(&mut Launcher, &ClickEvent, &mut Window, &mut Context<Launcher>) + 'static,
    {
        let owner = self.owner.clone();
        move |event, window, cx| {
            owner
                .update(cx, |this, cx| callback(this, event, window, cx))
                .ok();
        }
    }
}

impl Header {
    fn add_game_pill(&self, width: f32) -> Div {
        pill().child(
            button_tooltip(
                sized_button("add-game", "more", self.state.add_modal_open, width),
                "Add game or ROM folder",
            )
            .on_click(self.listener(|this, _, window, cx| {
                this.open_add_modal(window, cx);
            })),
        )
    }

    fn ring(&self, target: crate::desktop_pad::HeaderTarget, d: Stateful<Div>) -> Stateful<Div> {
        d.when(self.state.focused == Some(target), |d| {
            d.bg(rgba(crate::console::glyphs::FOCUS_BG))
                .border_1()
                .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
        })
    }

    fn stores(&self, width: f32) -> Div {
        let all = self.ring(
            crate::desktop_pad::HeaderTarget::AllStores,
            button_tooltip(
                sized_button("all-stores", "all", self.state.store.is_none(), width),
                "All platforms",
            ),
        )
        .on_click(self.listener(|this, _, _, cx| {
            this.store = None;
            this.filter(cx);
        }));
        pill()
            .child(all)
            .children(self.state.visible_stores.iter().copied().map(|i| {
                let name = STORES[i];
                self.ring(
                    crate::desktop_pad::HeaderTarget::Store(i),
                    button_tooltip(
                        sized_button(("store", i), name, self.state.store == Some(i), width),
                        STORE_NAMES[i],
                    ),
                )
                .on_click(self.listener(move |this, _, _, cx| {
                    this.store = Some(i);
                    this.filter(cx);
                }))
            }))
    }

    fn filter_toggle_button(&self, width: f32) -> Stateful<Div> {
        let active = self.state.active_extra_filters();
        let has_active = !active.is_empty();
        let tip = if has_active {
            format!("Filters · {}", active.join(", "))
        } else if self.state.filters_open {
            "Hide filters".to_owned()
        } else {
            "Filters".to_owned()
        };
        self.ring(
            crate::desktop_pad::HeaderTarget::Filters,
            button_tooltip(
                sized_button("header-filters", "filters", self.state.filters_open, width)
                    .relative()
                    .when(has_active && !self.state.filters_open, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(rems(0.24))
                                .right(rems(0.24))
                                .size(rems(0.46))
                                .rounded_full()
                                .bg(rgb(theme::ACCENT))
                                .shadow(theme::accent_glow(6.)),
                        )
                    }),
                tip,
            ),
        )
        .on_click(self.listener(|this, _, _, cx| {
            this.toggle_filters(cx);
        }))
    }

    fn reset_filters_pill(&self) -> Div {
        pill().child(
            button_tooltip(
                sized_button(
                    "header-filters-reset",
                    "edit-clear-symbolic",
                    false,
                    BUTTON_WIDTH,
                ),
                "Clear filters",
            )
            .on_click(self.listener(|this, _, _, cx| {
                this.reset_extra_filters(cx);
            })),
        )
    }

    fn access(&self) -> Div {
        pill().children(ACCESS_CHOICES.into_iter().enumerate().map(|(i, (icon, label))| {
            self.ring(
                crate::desktop_pad::HeaderTarget::Access(i as u8),
                filter_button(("access", i), icon, self.state.access == i as u8, label),
            )
            .on_click(
                self.listener(move |this, _, _, cx| {
                    this.access = i as u8;
                    if matches!(i, 3 | 4) {
                        this.status = 0;
                        this.os = 0;
                        this.previous_status = None;
                    } else if i == 1
                        && this.os == 0
                        && this.store.is_some_and(|store| STORES[store] == "xbox")
                    {
                        this.status = 0;
                    }
                    this.filter(cx);
                }),
            )
        }))
    }

    fn installation(&self) -> Div {
        let locked = self.state.os != 0;
        pill()
            .when(locked, |d| d.opacity(0.45))
            .children(STATUS_CHOICES.into_iter().enumerate().map(|(i, (icon_name, label))| {
                let selected = self.state.status == i as u8;
                if locked {
                    button_tooltip(
                        button_shell(("status", i), selected)
                            .w(rems(BUTTON_WIDTH))
                            .cursor_default()
                            .child(
                                icon(icon_name)
                                    .max_w(rems(BUTTON_WIDTH - 0.1))
                                    .max_h(rems(BUTTON_WIDTH - 0.1)),
                            ),
                        label,
                    )
                } else {
                    self.ring(
                        crate::desktop_pad::HeaderTarget::Status(i as u8),
                        filter_button(("status", i), icon_name, selected, label),
                    )
                    .on_click(self.listener(move |this, _, _, cx| {
                        this.status = i as u8;
                        this.filter(cx);
                    }))
                }
            }))
    }

    fn verification(&self) -> Div {
        self.verification_sized(BUTTON_WIDTH)
    }

    fn verification_sized(&self, width: f32) -> Div {
        pill()
            .child(
                self.ring(
                    crate::desktop_pad::HeaderTarget::AllVerification,
                    button_tooltip(
                        sized_button(
                            "all-verification",
                            "all",
                            self.state.verification.is_none(),
                            width,
                        ),
                        "All compatibility ratings",
                    ),
                )
                .on_click(self.listener(|this, _, _, cx| {
                    this.verification = None;
                    this.filter(cx);
                })),
            )
            .children(CompatibilityBadge::ALL.into_iter().map(|badge| {
                self.ring(
                    crate::desktop_pad::HeaderTarget::Verification(badge),
                    button_tooltip(
                        button_shell(badge.key(), self.state.verification == Some(badge))
                            .w(rems(width))
                            .hover(|s| s.bg(rgba(0xffffff29)))
                            .child(badge.icon()),
                        badge.label(),
                    ),
                )
                .on_click(self.listener(move |this, _, _, cx| {
                    this.verification = Some(badge);
                    this.filter(cx);
                }))
            }))
    }

    fn os(&self) -> Div {
        pill().children(OS_CHOICES.into_iter().enumerate().map(|(i, (icon, label))| {
            self.ring(
                crate::desktop_pad::HeaderTarget::Os(i as u8),
                filter_button(("os", i), icon, self.state.os == i as u8, label),
            )
            .on_click(
                self.listener(move |this, _, _, cx| {
                    this.select_os_filter(i as u8, cx);
                }),
            )
        }))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchSize {
    Compact,
    Short,
    Full,
}

impl SearchSize {
    pub fn for_width(width: f32) -> Self {
        if width < 9. {
            Self::Compact
        } else if width < 12. {
            Self::Short
        } else {
            Self::Full
        }
    }
}

pub(crate) fn search_field(
    id: &'static str,
    input_id: &'static str,
    search: &Entity<EditableTextState>,
    size: SearchSize,
    placeholder: &'static str,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let search_focus = search.focus_handle(cx);
    let search_active = search_focus.is_focused(window);
    let has_text = !search.read(cx).as_str().is_empty();
    let clear_search = search.downgrade();
    let clear_focus = search_focus.clone();
    let clear_id: SharedString = format!("{id}-clear").into();
    let clear_size = if size == SearchSize::Compact {
        1.7
    } else {
        1.85
    };
    pill()
        .id(id)
        .flex_1()
        .min_w_0()
        .max_w(rems(MAX_SEARCH_WIDTH))
        .h(rems(BAR_HEIGHT))
        .pl(rems(0.8))
        .pr(rems(if has_text { 0.45 } else { 0.8 }))
        .gap(rems(0.65))
        .when(size == SearchSize::Compact, |d| {
            d.pl(rems(0.5))
                .pr(rems(if has_text { 0.3 } else { 0.5 }))
                .gap(rems(0.45))
        })
        .when(search_active, |d| d.bg(rgba(0x2e2e2eb3)))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&search_focus, cx);
        })
        .child(icon("search"))
        .child(
            text_input(input_id)
                .state(search.downgrade())
                .placeholder(if size != SearchSize::Full {
                    "Search"
                } else {
                    placeholder
                })
                .placeholder_color(rgb(theme::TEXT_DIM))
                .caret_color(rgb_to_hsla(rgb(theme::ACCENT)))
                .selection_color(rgb_to_hsla(rgba(theme::ACCENT_HOVER)))
                .caret_blink_interval_500ms()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_x_scroll()
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .line_height(rems(1.6))
                .text_color(rgb(theme::TEXT_HI))
                .px(rems(0.3))
                .py(rems(0.25))
                .rounded_full(),
        )
        .when(has_text, |d| {
            d.child(
                button_tooltip(
                    button_shell(clear_id.clone(), false)
                        .group(clear_id.clone())
                        .role(Role::Button)
                        .size(rems(clear_size))
                        .hover(|s| s.bg(rgba(0xffffff24)))
                        .child(
                            icon("edit-clear-symbolic")
                                .size(rems(1.05))
                                .text_color(rgb(0xacbdb5))
                                .group_hover(clear_id, |s| s.text_color(rgb(0xf0f8f3))),
                        ),
                    "Clear search",
                )
                .on_click(move |_, window, cx| {
                    clear_search
                        .update(cx, |search, cx| search.emplace("", cx))
                        .ok();
                    window.focus(&clear_focus, cx);
                    cx.stop_propagation();
                }),
            )
        })
}

impl Render for Header {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_controls = crate::client_titlebar(window);
        let layout = self.state.layout();
        let top_button_width = layout.top_button_width;
        let show_stores = self.state.show_stores();
        let has_active_filters = !self.state.active_extra_filters().is_empty();
        let lower_row = || {
            div()
                .flex()
                .w_full()
                .justify_end()
                .gap(rems(PILL_GAP))
                .items_center()
        };
        bar()
            .h_auto()
            .flex_col()
            .gap(rems(ROW_GAP))
            .child(
                div()
                    .w_full()
                    .h(rems(BAR_HEIGHT))
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(rems(layout.search_gap))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(rems(layout.top_gap))
                            .child(self.access())
                            .child(self.add_game_pill(top_button_width)),
                    )
                    .child(if let Some(family) = self.state.controls_pill {
                        use crate::gamepad::Pad;
                        let hints: &[(Pad, &'static str)] = if layout.search_width >= 21. {
                            if self.state.query.is_empty() {
                                &[
                                    (Pad::A, "Open"),
                                    (Pad::X, "Actions"),
                                    (Pad::Y, "Search"),
                                    (Pad::Start, "Settings"),
                                ]
                            } else {
                                &[
                                    (Pad::A, "Open"),
                                    (Pad::Y, "Search"),
                                    (Pad::B, "Clear"),
                                ]
                            }
                        } else if layout.search_width >= 14. {
                            &[(Pad::A, "Open"), (Pad::X, "Actions"), (Pad::Y, "Search")]
                        } else {
                            &[(Pad::A, "Open"), (Pad::Y, "Search")]
                        };
                        self.ring(
                            crate::desktop_pad::HeaderTarget::Search,
                            crate::console::glyphs::controls_pill(
                                "pad-controls-pill",
                                family,
                                hints,
                                BAR_HEIGHT,
                                MAX_SEARCH_WIDTH,
                            ),
                        )
                        .on_click(self.listener(|this, _, window, cx| {
                            this.open_pad_search(window, cx);
                        }))
                    } else {
                        self.ring(
                            crate::desktop_pad::HeaderTarget::Search,
                            search_field(
                                "search-pill",
                                "search-games",
                                &self.search,
                                SearchSize::for_width(layout.search_width),
                                match self.state.access {
                                    3 => "Search stores",
                                    4 => "Search discounts",
                                    _ => "Search games",
                                },
                                window,
                                cx,
                            ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(rems(layout.top_gap))
                            .when_some(self.state.downloads.clone(), |d, label| {
                                d.child(
                                    self.ring(
                                        crate::desktop_pad::HeaderTarget::Downloads,
                                        crate::downloads::queue_pill(
                                            if layout.queue_icon_only {
                                                String::new()
                                            } else {
                                                label
                                            },
                                            self.state.downloads_open,
                                            self.downloads_bounds.clone(),
                                        ),
                                    )
                                    .on_click(
                                        self.listener(|this, _, _, cx| this.toggle_downloads(cx)),
                                    ),
                                )
                            })
                            .child(
                                pill()
                                    .child({
                                        let attention = self.state.friends_attention;
                                        let label = match self.state.friends_online {
                                            Some(n) if attention > 0 => {
                                                format!("Friends ({n} online · {attention} new)")
                                            }
                                            Some(n) => format!("Friends ({n} online)"),
                                            None => "Steam Friends".to_owned(),
                                        };
                                        self.ring(
                                            crate::desktop_pad::HeaderTarget::Friends,
                                            button_tooltip(
                                                sized_button(
                                                    "header-friends",
                                                    "users",
                                                    self.state.friends_open,
                                                    top_button_width,
                                                )
                                                .relative()
                                                .when(attention > 0, |d| {
                                                    d.child(
                                                        div()
                                                            .absolute()
                                                            .top(rems(0.24))
                                                            .right(rems(0.24))
                                                            .size(rems(0.5))
                                                            .rounded_full()
                                                            .bg(rgb(theme::ACCENT))
                                                            .shadow(theme::accent_glow(6.)),
                                                    )
                                                }),
                                                label,
                                            ),
                                        )
                                        .on_click(self.listener(|this, _, _, cx| {
                                            this.toggle_friends(cx);
                                        }))
                                    })
                                    .child(
                                        self.ring(
                                            crate::desktop_pad::HeaderTarget::Statistics,
                                            button_tooltip(
                                                sized_button(
                                                    "header-statistics",
                                                    "trending",
                                                    self.state.stats_open,
                                                    top_button_width,
                                                ),
                                                "Statistics & Steam Replay",
                                            ),
                                        )
                                        .on_click(self.listener(|this, _, _, cx| {
                                            if this.stats_modal.is_some() {
                                                this.close_statistics(cx);
                                            } else {
                                                this.open_statistics(cx);
                                            }
                                        })),
                                    ),
                            )
                            .child(
                                pill()
                                    .child(self.filter_toggle_button(top_button_width))
                                    .child(
                                        self.ring(
                                            crate::desktop_pad::HeaderTarget::Refresh,
                                            refresh_button(
                                                "sync",
                                                "Refresh games",
                                                top_button_width,
                                                self.state.syncing,
                                            ),
                                        )
                                        .on_click(self.listener(|this, _, _, cx| this.sync(cx))),
                                    )
                                    .child(self.ring(
                                        crate::desktop_pad::HeaderTarget::Settings,
                                        settings_button(
                                            self.owner.clone(),
                                            top_button_width,
                                            self.state.menu,
                                            Some(self.settings_bounds.clone()),
                                        ),
                                    )),
                            )
                            .when(show_controls, |d| {
                                d.child(window_controls(self.owner.clone(), top_button_width))
                            }),
                    ),
            )
            .when(layout.rows == 2, |d| {
                d.child(
                    lower_row()
                        .when(has_active_filters, |d| d.child(self.reset_filters_pill()))
                        .when(show_stores, |d| d.child(self.stores(BUTTON_WIDTH)))
                        .when(self.state.show_verification, |d| {
                            d.child(self.verification())
                        })
                        .child(self.installation())
                        .when(self.state.show_drives, |d| d.child(self.os())),
                )
            })
            .when(layout.rows == 3, |d| {
                d.child(
                    lower_row()
                        .when(show_stores, |d| d.child(self.stores(BUTTON_WIDTH)))
                        .when(self.state.show_verification, |d| {
                            d.child(self.verification())
                        }),
                )
                .child(
                    lower_row()
                        .when(has_active_filters, |d| d.child(self.reset_filters_pill()))
                        .child(self.installation())
                        .when(self.state.show_drives, |d| d.child(self.os())),
                )
            })
    }
}
