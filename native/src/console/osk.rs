use super::glyphs::{glyph_badge, glyph_badge_compact};
use crate::{
    gamepad::{GlyphFamily, Pad},
    header::pill,
    icons::icon,
    theme,
};
use gpui::{prelude::*, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OskLayer {
    Letters,
    Symbols,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OskKey {
    Char(char),
    Shift,
    Symbols,
    Backspace,
    Enter,
    Clear,
    Space,
}

impl OskKey {
    fn basis(self) -> f32 {
        match self {
            Self::Char(_) => 3.4,
            Self::Shift | Self::Symbols => 5.2,
            Self::Backspace | Self::Enter => 5.8,
            Self::Clear => 5.2,
            Self::Space => 28.0,
        }
    }
}

const LETTER_ROW_0: [OskKey; 11] = [
    OskKey::Char('1'),
    OskKey::Char('2'),
    OskKey::Char('3'),
    OskKey::Char('4'),
    OskKey::Char('5'),
    OskKey::Char('6'),
    OskKey::Char('7'),
    OskKey::Char('8'),
    OskKey::Char('9'),
    OskKey::Char('0'),
    OskKey::Backspace,
];

const LETTER_ROW_1: [OskKey; 11] = [
    OskKey::Char('q'),
    OskKey::Char('w'),
    OskKey::Char('e'),
    OskKey::Char('r'),
    OskKey::Char('t'),
    OskKey::Char('y'),
    OskKey::Char('u'),
    OskKey::Char('i'),
    OskKey::Char('o'),
    OskKey::Char('p'),
    OskKey::Enter,
];

const LETTER_ROW_2: [OskKey; 11] = [
    OskKey::Shift,
    OskKey::Char('a'),
    OskKey::Char('s'),
    OskKey::Char('d'),
    OskKey::Char('f'),
    OskKey::Char('g'),
    OskKey::Char('h'),
    OskKey::Char('j'),
    OskKey::Char('k'),
    OskKey::Char('l'),
    OskKey::Char('-'),
];

const LETTER_ROW_3: [OskKey; 11] = [
    OskKey::Symbols,
    OskKey::Char('z'),
    OskKey::Char('x'),
    OskKey::Char('c'),
    OskKey::Char('v'),
    OskKey::Char('b'),
    OskKey::Char('n'),
    OskKey::Char('m'),
    OskKey::Char(','),
    OskKey::Char('.'),
    OskKey::Clear,
];

const SYMBOL_ROW_0: [OskKey; 11] = [
    OskKey::Char('!'),
    OskKey::Char('@'),
    OskKey::Char('#'),
    OskKey::Char('$'),
    OskKey::Char('%'),
    OskKey::Char('^'),
    OskKey::Char('&'),
    OskKey::Char('*'),
    OskKey::Char('('),
    OskKey::Char(')'),
    OskKey::Backspace,
];

const SYMBOL_ROW_1: [OskKey; 11] = [
    OskKey::Char('-'),
    OskKey::Char('_'),
    OskKey::Char('='),
    OskKey::Char('+'),
    OskKey::Char('['),
    OskKey::Char(']'),
    OskKey::Char('{'),
    OskKey::Char('}'),
    OskKey::Char('\\'),
    OskKey::Char('|'),
    OskKey::Enter,
];

const SYMBOL_ROW_2: [OskKey; 11] = [
    OskKey::Shift,
    OskKey::Char(';'),
    OskKey::Char(':'),
    OskKey::Char('\''),
    OskKey::Char('"'),
    OskKey::Char('<'),
    OskKey::Char('>'),
    OskKey::Char('/'),
    OskKey::Char('?'),
    OskKey::Char('~'),
    OskKey::Char('`'),
];

const SYMBOL_ROW_3: [OskKey; 11] = [
    OskKey::Symbols,
    OskKey::Char('€'),
    OskKey::Char('£'),
    OskKey::Char('¥'),
    OskKey::Char('°'),
    OskKey::Char('•'),
    OskKey::Char('…'),
    OskKey::Char('('),
    OskKey::Char(')'),
    OskKey::Char(':'),
    OskKey::Clear,
];

const SPACE_ROW: [OskKey; 1] = [OskKey::Space];
const ROW_COUNT: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OskTarget {
    LibrarySearch,
    ModSearch,
    ModProfileName,
    WifiPassword { ssid: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OskAction {
    None,
    Changed(String),
    Submit(String),
    Cancel,
}

#[derive(Clone, Debug)]
pub struct OskState {
    pub title: String,
    pub target: OskTarget,
    pub initial: String,
    pub text: String,
    pub row: usize,
    pub col: usize,
    pub shift: bool,
    pub layer: OskLayer,
}

impl OskState {
    pub fn new(title: impl Into<String>, target: OskTarget, initial: &str) -> Self {
        Self {
            title: title.into(),
            target,
            initial: initial.to_owned(),
            text: initial.to_owned(),
            row: 1,
            col: 0,
            shift: false,
            layer: OskLayer::Letters,
        }
    }

    fn row_keys(&self, row: usize) -> &'static [OskKey] {
        match (self.layer, row) {
            (OskLayer::Letters, 0) => &LETTER_ROW_0,
            (OskLayer::Letters, 1) => &LETTER_ROW_1,
            (OskLayer::Letters, 2) => &LETTER_ROW_2,
            (OskLayer::Letters, 3) => &LETTER_ROW_3,
            (OskLayer::Symbols, 0) => &SYMBOL_ROW_0,
            (OskLayer::Symbols, 1) => &SYMBOL_ROW_1,
            (OskLayer::Symbols, 2) => &SYMBOL_ROW_2,
            (OskLayer::Symbols, 3) => &SYMBOL_ROW_3,
            _ => &SPACE_ROW,
        }
    }

    pub fn row_len(&self, row: usize) -> usize {
        self.row_keys(row).len()
    }

    fn resolved_char(&self, ch: char) -> char {
        if self.shift && self.layer == OskLayer::Letters {
            match ch {
                '-' => '_',
                ',' => ';',
                '.' => ':',
                other => other.to_ascii_uppercase(),
            }
        } else {
            ch
        }
    }

    pub fn step(&mut self, pad: Pad) {
        let (r, c) = (self.row, self.col);
        match pad {
            Pad::Left => {
                let len = self.row_len(r);
                self.col = if c == 0 { len - 1 } else { c - 1 };
            }
            Pad::Right => {
                self.col = (c + 1) % self.row_len(r);
            }
            Pad::Up if r > 0 => {
                self.row = r - 1;
                if r == ROW_COUNT - 1 {
                    self.col = 5;
                }
            }
            Pad::Down if r + 1 < ROW_COUNT => {
                self.row = r + 1;
                if self.row == ROW_COUNT - 1 {
                    self.col = 0;
                }
            }
            _ => {}
        }
        self.col = self.col.min(self.row_len(self.row) - 1);
    }

    pub fn activate_key(&mut self, row: usize, col: usize) -> OskAction {
        self.row = row.min(ROW_COUNT - 1);
        self.col = col.min(self.row_len(self.row) - 1);
        self.press_current()
    }

    pub fn press_current(&mut self) -> OskAction {
        let key = self.row_keys(self.row)[self.col];
        match key {
            OskKey::Char(ch) => {
                self.text.push(self.resolved_char(ch));
                self.shift = false;
                OskAction::Changed(self.text.clone())
            }
            OskKey::Shift => {
                self.shift = !self.shift;
                OskAction::None
            }
            OskKey::Symbols => {
                self.layer = match self.layer {
                    OskLayer::Letters => OskLayer::Symbols,
                    OskLayer::Symbols => OskLayer::Letters,
                };
                self.shift = false;
                OskAction::None
            }
            OskKey::Backspace => {
                self.text.pop();
                OskAction::Changed(self.text.clone())
            }
            OskKey::Clear => {
                self.text.clear();
                OskAction::Changed(self.text.clone())
            }
            OskKey::Space => {
                self.text.push(' ');
                OskAction::Changed(self.text.clone())
            }
            OskKey::Enter => OskAction::Submit(self.text.clone()),
        }
    }

    pub fn on_pad(&mut self, pad: Pad) -> OskAction {
        match pad {
            Pad::Up | Pad::Down | Pad::Left | Pad::Right => {
                self.step(pad);
                OskAction::None
            }
            Pad::A => self.press_current(),
            Pad::X => {
                self.text.pop();
                OskAction::Changed(self.text.clone())
            }
            Pad::Y => {
                self.text.push(' ');
                OskAction::Changed(self.text.clone())
            }
            Pad::LT => {
                self.shift = !self.shift;
                OskAction::None
            }
            Pad::LB => {
                self.layer = match self.layer {
                    OskLayer::Letters => OskLayer::Symbols,
                    OskLayer::Symbols => OskLayer::Letters,
                };
                self.shift = false;
                OskAction::None
            }
            Pad::RB => {
                self.text.clear();
                OskAction::Changed(self.text.clone())
            }
            Pad::Start | Pad::RT => OskAction::Submit(self.text.clone()),
            Pad::B => OskAction::Cancel,
            _ => OskAction::None,
        }
    }

    pub fn on_key(&mut self, ks: &Keystroke) -> Option<OskAction> {
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return None;
        }
        Some(match ks.key.as_str() {
            "backspace" => {
                self.text.pop();
                OskAction::Changed(self.text.clone())
            }
            "enter" => OskAction::Submit(self.text.clone()),
            "escape" => OskAction::Cancel,
            "space" => {
                self.text.push(' ');
                OskAction::Changed(self.text.clone())
            }
            "up" => {
                self.step(Pad::Up);
                OskAction::None
            }
            "down" => {
                self.step(Pad::Down);
                OskAction::None
            }
            "left" => {
                self.step(Pad::Left);
                OskAction::None
            }
            "right" => {
                self.step(Pad::Right);
                OskAction::None
            }
            _ => match ks.key_char.as_deref() {
                Some(s) if !s.is_empty() && s.chars().all(|c| !c.is_control()) => {
                    self.text.push_str(s);
                    OskAction::Changed(self.text.clone())
                }
                _ => return None,
            },
        })
    }
}

pub fn render_osk(
    osk: &OskState,
    family: GlyphFamily,
    on_press: impl Fn(usize, usize, &mut Window, &mut App) + Clone + 'static,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let mut grid = div().w_full().flex().flex_col().gap(rems(0.45));
    for r in 0..ROW_COUNT {
        let keys = osk.row_keys(r);
        let on_press_row = on_press.clone();
        grid = grid.child(div().w_full().flex().gap(rems(0.45)).children(
            keys.iter().copied().enumerate().map(move |(c, key)| {
                let on_press_key = on_press_row.clone();
                let focused = osk.row == r && osk.col == c;
                let active = (key == OskKey::Shift && osk.shift)
                    || (key == OskKey::Symbols && osk.layer == OskLayer::Symbols);
                let accent = key == OskKey::Enter;
                let fg = if focused {
                    rgb(0x16181a)
                } else {
                    rgb(theme::TEXT_HI)
                };
                let bg = if focused {
                    rgb(theme::TEXT_HI)
                } else if accent {
                    rgba(0xffffff2c)
                } else if active {
                    rgba(0xffffff38)
                } else {
                    rgba(0xffffff14)
                };

                let mut btn = div()
                    .id(("osk-key", r * 16 + c))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(rems(0.5))
                    .flex_1()
                    .flex_basis(rems(key.basis()))
                    .min_w_0()
                    .h(rems(3.25))
                    .rounded(rems(0.8))
                    .cursor_pointer()
                    .bg(bg)
                    .text_color(fg)
                    .text_size(rems(1.25))
                    .font_weight(if focused || accent {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .border_2()
                    .border_color(if focused {
                        rgb(theme::ACCENT).into()
                    } else {
                        rgba(0x00000000)
                    })
                    .when(focused, |d| d.shadow(theme::accent_glow(10.)))
                    .when(!focused, |d| d.hover(|s| s.bg(rgba(0xffffff26))))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        on_press_key(r, c, window, cx);
                    });

                btn = match key {
                    OskKey::Char(ch) => btn.child(osk.resolved_char(ch).to_string()),
                    OskKey::Shift => btn
                        .child(icon("arrow-big-up").size(rems(1.55)).text_color(fg))
                        .child(glyph_badge_compact(family, Pad::LT)),
                    OskKey::Symbols => btn
                        .child(if osk.layer == OskLayer::Letters {
                            "123"
                        } else {
                            "ABC"
                        })
                        .child(glyph_badge_compact(family, Pad::LB)),
                    OskKey::Backspace => btn
                        .child(icon("delete").size(rems(1.55)).text_color(fg))
                        .child(glyph_badge_compact(family, Pad::X)),
                    OskKey::Enter => btn
                        .child(icon("corner-down-left").size(rems(1.55)).text_color(fg))
                        .child(glyph_badge_compact(family, Pad::RT)),
                    OskKey::Clear => btn
                        .child(icon("trash").size(rems(1.5)).text_color(fg))
                        .child(glyph_badge_compact(family, Pad::RB)),
                    OskKey::Space => btn
                        .child(icon("space").size(rems(1.6)).text_color(fg))
                        .child(glyph_badge_compact(family, Pad::Y)),
                };
                btn
            }),
        ));
    }

    let display_text = if osk.text.is_empty() {
        "│".to_owned()
    } else {
        format!("{}│", osk.text)
    };

    div()
        .id("osk-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x00000078))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            on_cancel(window, cx);
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(rems(1.3))
                .px(rems(1.3))
                .flex()
                .justify_center()
                .child(
                    pill()
                        .id("osk-sheet")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(rems(56.))
                        .max_w(relative(0.96))
                        .rounded(rems(1.5))
                        .p(rems(1.25))
                        .bg(rgba(0x141618f2))
                        .border_1()
                        .border_color(rgba(0xffffff1a))
                        .shadow_lg()
                        .flex_col()
                        .items_stretch()
                        .gap(rems(0.85))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(rems(1.2))
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child(osk.title.clone()),
                                )
                                .child(glyph_badge(family, Pad::B)),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(rems(3.0))
                                .px(rems(1.))
                                .rounded(rems(0.85))
                                .bg(rgba(0x0b0c0eb8))
                                .border_1()
                                .border_color(rgba(0xffffff2c))
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .text_size(rems(1.25))
                                .text_color(rgb(theme::TEXT_HI))
                                .child(display_text),
                        )
                        .child(grid)
                        .with_animation(
                            "osk-slide-in",
                            Animation::new(millis(190)).with_easing(ease_out_quint()),
                            |sheet, progress| {
                                sheet
                                    .opacity(0.25 + 0.75 * progress)
                                    .mt(rems((1.0 - progress) * 4.5))
                            },
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{OskAction, OskLayer, OskState, OskTarget, ROW_COUNT};
    use crate::gamepad::Pad;
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn osk_navigation_wraps_and_reaches_space_row() {
        let mut osk = OskState::new("Search games", OskTarget::LibrarySearch, "");
        assert_eq!((osk.row, osk.col), (1, 0));
        osk.step(Pad::Left);
        assert_eq!((osk.row, osk.col), (1, 10));
        osk.step(Pad::Right);
        assert_eq!((osk.row, osk.col), (1, 0));
        osk.step(Pad::Down);
        osk.step(Pad::Down);
        osk.step(Pad::Down);
        assert_eq!(osk.row, ROW_COUNT - 1);
        assert_eq!(osk.col, 0);
        osk.step(Pad::Up);
        assert_eq!(osk.row, ROW_COUNT - 2);
    }

    #[test]
    fn osk_typing_shift_symbols_enter_delete_clear_and_cancel_work() {
        let mut osk = OskState::new("Search games", OskTarget::LibrarySearch, "ha");
        assert_eq!(osk.on_pad(Pad::LT), OskAction::None);
        assert!(osk.shift);
        assert_eq!(osk.on_pad(Pad::A), OskAction::Changed("haQ".into()));
        assert!(!osk.shift);
        assert_eq!(osk.on_pad(Pad::LB), OskAction::None);
        assert_eq!(osk.layer, OskLayer::Symbols);
        assert_eq!(osk.on_pad(Pad::A), OskAction::Changed("haQ-".into()));
        assert_eq!(osk.on_pad(Pad::Y), OskAction::Changed("haQ- ".into()));
        assert_eq!(osk.on_pad(Pad::X), OskAction::Changed("haQ-".into()));
        assert_eq!(osk.on_pad(Pad::RT), OskAction::Submit("haQ-".into()));
        assert_eq!(osk.on_pad(Pad::RB), OskAction::Changed(String::new()));
        assert_eq!(osk.on_pad(Pad::B), OskAction::Cancel);
    }

    #[test]
    fn osk_accepts_physical_keyboard_input() {
        let mut osk = OskState::new("Profile name", OskTarget::ModProfileName, "");
        let ks = |key: &str, ch: Option<&str>| Keystroke {
            modifiers: Modifiers::default(),
            key: key.into(),
            key_char: ch.map(Into::into),
        };
        assert_eq!(osk.on_key(&ks("a", Some("a"))), Some(OskAction::Changed("a".into())));
        assert_eq!(osk.on_key(&ks("space", None)), Some(OskAction::Changed("a ".into())));
        assert_eq!(osk.on_key(&ks("backspace", None)), Some(OskAction::Changed("a".into())));
        assert_eq!(osk.on_key(&ks("enter", None)), Some(OskAction::Submit("a".into())));
        assert_eq!(osk.on_key(&ks("escape", None)), Some(OskAction::Cancel));
    }

    #[test]
    fn osk_enter_key_submits_and_activate_clamps() {
        let mut osk = OskState::new("Search", OskTarget::LibrarySearch, "doom");
        assert_eq!(osk.activate_key(1, 10), OskAction::Submit("doom".into()));
        assert_eq!(osk.activate_key(99, 99), OskAction::Changed("doom ".into()));
    }
}
