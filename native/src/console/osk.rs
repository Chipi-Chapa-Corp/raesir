use super::glyphs::{FOCUS_ACCENT, glyph_badge};
use crate::{
    gamepad::{GlyphFamily, Pad},
    header::pill,
};
use gpui::{prelude::*, *};

const ROWS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm.,/"];
const SPECIAL: [&str; 5] = ["Shift", "Space", "⌫", "Clear", "Done"];
const SPECIAL_ROW: usize = ROWS.len();

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OskTarget {
    LibrarySearch,
    ModSearch,
    ModProfileName,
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
        }
    }

    pub fn row_len(row: usize) -> usize {
        if row == SPECIAL_ROW {
            SPECIAL.len()
        } else {
            ROWS[row].chars().count()
        }
    }

    pub fn key_at(&self, row: usize, col: usize) -> char {
        let ch = ROWS[row].chars().nth(col).unwrap_or(' ');
        if self.shift {
            match ch {
                '-' => '_',
                '.' => ':',
                ',' => ';',
                '/' => '?',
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
                let len = Self::row_len(r);
                self.col = if c == 0 { len - 1 } else { c - 1 };
            }
            Pad::Right => {
                self.col = (c + 1) % Self::row_len(r);
            }
            Pad::Up if r > 0 => {
                self.row = r - 1;
                if r == SPECIAL_ROW {
                    self.col = (c * 10 + 5) / SPECIAL.len();
                }
            }
            Pad::Down if r < SPECIAL_ROW => {
                self.row = r + 1;
                if self.row == SPECIAL_ROW {
                    self.col = (c * SPECIAL.len() / 10).min(SPECIAL.len() - 1);
                }
            }
            _ => {}
        }
        self.col = self.col.min(Self::row_len(self.row) - 1);
    }

    pub fn activate_key(&mut self, row: usize, col: usize) -> OskAction {
        self.row = row.min(SPECIAL_ROW);
        self.col = col.min(Self::row_len(self.row) - 1);
        self.press_current()
    }

    pub fn press_current(&mut self) -> OskAction {
        if self.row == SPECIAL_ROW {
            match self.col {
                0 => {
                    self.shift = !self.shift;
                    OskAction::None
                }
                1 => {
                    self.text.push(' ');
                    OskAction::Changed(self.text.clone())
                }
                2 => {
                    self.text.pop();
                    OskAction::Changed(self.text.clone())
                }
                3 => {
                    self.text.clear();
                    OskAction::Changed(self.text.clone())
                }
                _ => OskAction::Submit(self.text.clone()),
            }
        } else {
            let ch = self.key_at(self.row, self.col);
            self.text.push(ch);
            self.shift = false;
            OskAction::Changed(self.text.clone())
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
            Pad::LB | Pad::LT => {
                self.shift = !self.shift;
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

    pub fn hints() -> &'static [(Pad, &'static str)] {
        &[
            (Pad::A, "Type"),
            (Pad::X, "Delete"),
            (Pad::Y, "Space"),
            (Pad::LB, "Shift"),
            (Pad::Start, "Done"),
            (Pad::B, "Cancel"),
        ]
    }
}

pub fn render_osk(
    osk: &OskState,
    family: GlyphFamily,
    on_press: impl Fn(usize, usize, &mut Window, &mut App) + Clone + 'static,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let key_el = |id: ElementId, label: String, focused: bool, active: bool, basis: f32| {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .flex_1()
            .flex_basis(rems(basis))
            .min_w_0()
            .h(rems(3.1))
            .rounded(rems(0.75))
            .cursor_pointer()
            .text_size(rems(1.15))
            .when(focused, |d| {
                d.bg(rgb(FOCUS_ACCENT))
                    .text_color(rgb(0x16261d))
                    .font_weight(FontWeight::BOLD)
            })
            .when(!focused, |d| {
                d.bg(if active {
                    rgba(0x9ff4bc33)
                } else {
                    rgba(0xffffff14)
                })
                .hover(|s| s.bg(rgba(0xffffff26)))
                .text_color(rgb(0xf0f8f3))
            })
            .child(label)
    };

    let mut grid = div().w_full().flex().flex_col().gap(rems(0.45));
    for (r, line) in ROWS.iter().enumerate() {
        let on_press_row = on_press.clone();
        grid = grid.child(div().w_full().flex().gap(rems(0.45)).children(
            line.chars().enumerate().map(move |(c, _)| {
                let on_press_key = on_press_row.clone();
                key_el(
                    ("osk-key", r * 16 + c).into(),
                    osk.key_at(r, c).to_string(),
                    osk.row == r && osk.col == c,
                    false,
                    3.2,
                )
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    on_press_key(r, c, window, cx);
                })
            }),
        ));
    }

    let on_press_special = on_press.clone();
    grid = grid.child(div().w_full().flex().gap(rems(0.45)).children(
        SPECIAL.iter().enumerate().map(move |(c, label)| {
            let on_press_key = on_press_special.clone();
            let basis = match c {
                1 => 14.0,
                4 => 7.0,
                _ => 5.5,
            };
            key_el(
                ("osk-special", c).into(),
                (*label).to_owned(),
                osk.row == SPECIAL_ROW && osk.col == c,
                c == 0 && osk.shift,
                basis,
            )
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                on_press_key(SPECIAL_ROW, c, window, cx);
            })
        }),
    ));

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
                .bottom(rems(4.2))
                .px(rems(1.5))
                .flex()
                .justify_center()
                .child(
                    pill()
                        .id("osk-sheet")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(rems(48.))
                        .max_w(relative(0.96))
                        .rounded(rems(1.5))
                        .p(rems(1.35))
                        .bg(rgba(0x161917eb))
                        .border_1()
                        .border_color(rgba(0xffffff1a))
                        .shadow_lg()
                        .flex_col()
                        .items_stretch()
                        .gap(rems(0.9))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(rems(1.15))
                                        .child(osk.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.6))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.3))
                                                .child(glyph_badge(family, Pad::X))
                                                .child(
                                                    div()
                                                        .text_size(rems(0.85))
                                                        .text_color(rgb(0xb8c9c0))
                                                        .child("Delete"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.3))
                                                .child(glyph_badge(family, Pad::Start))
                                                .child(
                                                    div()
                                                        .text_size(rems(0.85))
                                                        .text_color(rgb(0xb8c9c0))
                                                        .child("Done"),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(rems(3.1))
                                .px(rems(1.))
                                .rounded(rems(0.85))
                                .bg(rgba(0x0b0e0cb8))
                                .border_1()
                                .border_color(rgba(0x9ff4bc55))
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .text_size(rems(1.25))
                                .text_color(rgb(0xf0f8f3))
                                .child(display_text),
                        )
                        .child(grid),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{OskAction, OskState, OskTarget, SPECIAL_ROW};
    use crate::gamepad::Pad;
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn osk_navigation_wraps_and_maps_special_row() {
        let mut osk = OskState::new("Search games", OskTarget::LibrarySearch, "");
        assert_eq!((osk.row, osk.col), (1, 0));
        osk.step(Pad::Left);
        assert_eq!((osk.row, osk.col), (1, 9));
        osk.step(Pad::Right);
        assert_eq!((osk.row, osk.col), (1, 0));
        osk.step(Pad::Down);
        osk.step(Pad::Down);
        osk.step(Pad::Down);
        assert_eq!(osk.row, SPECIAL_ROW);
        assert_eq!(osk.col, 0);
        osk.step(Pad::Right);
        assert_eq!(osk.col, 1);
        osk.step(Pad::Up);
        assert_eq!(osk.row, SPECIAL_ROW - 1);
    }

    #[test]
    fn osk_typing_shift_delete_clear_and_submit_work() {
        let mut osk = OskState::new("Search games", OskTarget::LibrarySearch, "ha");
        assert_eq!(osk.on_pad(Pad::LB), OskAction::None);
        assert!(osk.shift);
        assert_eq!(osk.on_pad(Pad::A), OskAction::Changed("haQ".into()));
        assert!(!osk.shift);
        assert_eq!(osk.on_pad(Pad::Y), OskAction::Changed("haQ ".into()));
        assert_eq!(osk.on_pad(Pad::X), OskAction::Changed("haQ".into()));
        assert_eq!(osk.on_pad(Pad::Start), OskAction::Submit("haQ".into()));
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
    fn osk_shift_transforms_punctuation_and_activate_clamps() {
        let mut osk = OskState::new("Search", OskTarget::LibrarySearch, "");
        osk.shift = true;
        assert_eq!(osk.key_at(2, 9), '_');
        assert_eq!(osk.key_at(3, 9), '?');
        assert_eq!(osk.activate_key(99, 99), OskAction::Submit(String::new()));
    }
}
