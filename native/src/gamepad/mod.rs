use futures::channel::mpsc::UnboundedReceiver;
use gpui::Keystroke;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(not(any(target_os = "linux", windows)))]
mod stub;

#[cfg(target_os = "linux")]
use linux as backend;
#[cfg(windows)]
use windows as backend;
#[cfg(not(any(target_os = "linux", windows)))]
use stub as backend;

const REPEAT_AFTER: Duration = Duration::from_millis(380);
const REPEAT_EVERY: Duration = Duration::from_millis(85);
const SCROLL_EVERY: Duration = Duration::from_millis(55);
const STICK_ON: f32 = 0.55;
const STICK_OFF: f32 = 0.35;
const TRIGGER_ON: f32 = 0.70;
const TRIGGER_OFF: f32 = 0.55;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HapticCue {
    Tick,
    Confirm,
    Back,
    Tab,
    Open,
    Boundary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pad {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    LB,
    RB,
    LT,
    RT,
    Start,
    Select,
    ScrollUp,
    ScrollDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    LB,
    RB,
    LT,
    RT,
    Start,
    Guide,
    Select,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlyphFamily {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
    SteamDeck,
}

impl GlyphFamily {
    pub fn host_default() -> Self {
        #[cfg(target_os = "linux")]
        if let Ok(product) = std::fs::read_to_string("/sys/devices/virtual/dmi/id/product_name") {
            let p = product.trim();
            if p.eq_ignore_ascii_case("Jupiter") || p.eq_ignore_ascii_case("Galileo") {
                return Self::SteamDeck;
            }
        }
        Self::Xbox
    }

    pub fn detect(name: &str, vendor_id: Option<u16>) -> Self {
        match vendor_id {
            Some(0x054c) => return Self::PlayStation,
            Some(0x057e) => return Self::Nintendo,
            Some(0x28de) => return Self::SteamDeck,
            Some(0x045e) => return Self::Xbox,
            _ => {}
        }
        let lower = name.to_ascii_lowercase();
        let has = |keys: &[&str]| keys.iter().any(|k| lower.contains(k));
        if has(&["xbox", "microsoft", "x-box"]) {
            Self::Xbox
        } else if has(&[
            "dualsense",
            "dualshock",
            "playstation",
            "ps3",
            "ps4",
            "ps5",
            "sony",
        ]) || lower.trim() == "wireless controller"
        {
            Self::PlayStation
        } else if has(&[
            "nintendo",
            "pro controller",
            "joy-con",
            "joycon",
            "switch",
        ]) {
            Self::Nintendo
        } else if has(&["steam deck", "valve", "steam controller"]) {
            Self::SteamDeck
        } else {
            Self::Xbox
        }
    }

    pub fn confirms_east(self) -> bool {
        self == Self::Nintendo
    }

    pub fn button_label(self, button: Pad) -> &'static str {
        match (self, button) {
            (Self::PlayStation, Pad::A) => "✕",
            (Self::PlayStation, Pad::B) => "○",
            (Self::PlayStation, Pad::X) => "□",
            (Self::PlayStation, Pad::Y) => "△",
            (Self::PlayStation, Pad::LB) => "L1",
            (Self::PlayStation, Pad::RB) => "R1",
            (Self::PlayStation, Pad::LT) => "L2",
            (Self::PlayStation, Pad::RT) => "R2",
            (Self::PlayStation, Pad::Start) => "Options",
            (Self::PlayStation, Pad::Select) => "Share",
            (Self::SteamDeck, Pad::LB) => "L1",
            (Self::SteamDeck, Pad::RB) => "R1",
            (Self::SteamDeck, Pad::LT) => "L2",
            (Self::SteamDeck, Pad::RT) => "R2",
            (Self::SteamDeck, Pad::Start) => "≡",
            (Self::SteamDeck, Pad::Select) => "⋯",
            (Self::Nintendo, Pad::A) => "A",
            (Self::Nintendo, Pad::B) => "B",
            (Self::Nintendo, Pad::X) => "Y",
            (Self::Nintendo, Pad::Y) => "X",
            (Self::Nintendo, Pad::LB) => "L",
            (Self::Nintendo, Pad::RB) => "R",
            (Self::Nintendo, Pad::LT) => "ZL",
            (Self::Nintendo, Pad::RT) => "ZR",
            (Self::Nintendo, Pad::Start) => "+",
            (Self::Nintendo, Pad::Select) => "-",
            (_, Pad::A) => "A",
            (_, Pad::B) => "B",
            (_, Pad::X) => "X",
            (_, Pad::Y) => "Y",
            (_, Pad::LB) => "LB",
            (_, Pad::RB) => "RB",
            (_, Pad::LT) => "LT",
            (_, Pad::RT) => "RT",
            (_, Pad::Start) => "≡",
            (_, Pad::Select) => "⋯",
            (_, Pad::Up) => "↑",
            (_, Pad::Down) => "↓",
            (_, Pad::Left) => "←",
            (_, Pad::Right) => "→",
            (_, Pad::ScrollUp | Pad::ScrollDown) => "RS",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PadEvent {
    Press(Pad),
    Release(Pad),
    Connected {
        name: String,
        family: GlyphFamily,
        plugged: bool,
    },
    Disconnected {
        remaining: Option<(String, GlyphFamily)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StickAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    DPadX,
    DPadY,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RawEvent {
    Button(PadButton, bool),
    Axis(StickAxis, f32),
    Trigger { right: bool, value: f32 },
    Connected {
        name: String,
        family: GlyphFamily,
        plugged: bool,
    },
    Disconnected {
        remaining: Option<(String, GlyphFamily)>,
    },
}

#[derive(Default)]
pub struct Repeater {
    held: Option<(Pad, Instant)>,
    left: Option<Pad>,
    right: Option<Pad>,
}

impl Repeater {
    pub fn press(&mut self, pad: Pad, now: Instant) -> Pad {
        self.held = Some((pad, now + REPEAT_AFTER));
        pad
    }

    pub fn release(&mut self, pad: Pad) {
        if self.held.is_some_and(|(held, _)| held == pad) {
            self.held = None;
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn stick(&mut self, right_stick: bool, x: f32, y: f32, now: Instant) -> Option<Pad> {
        let current = if right_stick { self.right } else { self.left };
        let threshold = |p: Option<Pad>, wanted: Pad| {
            if p == Some(wanted) {
                STICK_OFF
            } else {
                STICK_ON
            }
        };
        let dir = if right_stick {
            if y >= threshold(current, Pad::ScrollUp) {
                Some(Pad::ScrollUp)
            } else if y <= -threshold(current, Pad::ScrollDown) {
                Some(Pad::ScrollDown)
            } else {
                None
            }
        } else if x.abs() > y.abs() {
            if x >= threshold(current, Pad::Right) {
                Some(Pad::Right)
            } else if x <= -threshold(current, Pad::Left) {
                Some(Pad::Left)
            } else {
                None
            }
        } else if y >= threshold(current, Pad::Up) {
            Some(Pad::Up)
        } else if y <= -threshold(current, Pad::Down) {
            Some(Pad::Down)
        } else {
            None
        };
        if dir == current {
            return None;
        }
        if let Some(old) = current {
            self.release(old);
        }
        if right_stick {
            self.right = dir;
        } else {
            self.left = dir;
        }
        dir.map(|d| self.press(d, now))
    }

    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.held.map(|(_, at)| at.saturating_duration_since(now))
    }

    pub fn tick(&mut self, now: Instant) -> Option<Pad> {
        let (pad, at) = self.held?;
        if now < at {
            return None;
        }
        let every = if matches!(pad, Pad::ScrollUp | Pad::ScrollDown) {
            SCROLL_EVERY
        } else {
            REPEAT_EVERY
        };
        self.held = Some((pad, now + every));
        Some(pad)
    }
}

fn is_repeatable(pad: Pad) -> bool {
    matches!(
        pad,
        Pad::Up | Pad::Down | Pad::Left | Pad::Right | Pad::ScrollUp | Pad::ScrollDown
    )
}

fn button_to_pad(button: PadButton, confirm_east: bool) -> Pad {
    match button {
        PadButton::South if confirm_east => Pad::B,
        PadButton::East if confirm_east => Pad::A,
        PadButton::South => Pad::A,
        PadButton::East => Pad::B,
        PadButton::West => Pad::X,
        PadButton::North => Pad::Y,
        PadButton::LB => Pad::LB,
        PadButton::RB => Pad::RB,
        PadButton::LT => Pad::LT,
        PadButton::RT => Pad::RT,
        PadButton::Start | PadButton::Guide => Pad::Start,
        PadButton::Select => Pad::Select,
        PadButton::Up => Pad::Up,
        PadButton::Down => Pad::Down,
        PadButton::Left => Pad::Left,
        PadButton::Right => Pad::Right,
    }
}

#[derive(Default)]
pub(crate) struct Translator {
    repeater: Repeater,
    lx: f32,
    ly: f32,
    rx: f32,
    ry: f32,
    hx: f32,
    hy: f32,
    triggers: [bool; 2],
    family: GlyphFamily,
}

impl Translator {
    pub fn event(&mut self, ev: RawEvent, now: Instant) -> Option<PadEvent> {
        let swap_ab = self.family.confirms_east();
        match ev {
            RawEvent::Button(button, true) => {
                let pad = button_to_pad(button, swap_ab);
                let out = if is_repeatable(pad) {
                    self.repeater.press(pad, now)
                } else {
                    pad
                };
                Some(PadEvent::Press(out))
            }
            RawEvent::Button(button, false) => {
                let pad = button_to_pad(button, swap_ab);
                self.repeater.release(pad);
                Some(PadEvent::Release(pad))
            }
            RawEvent::Axis(axis, value) => {
                match axis {
                    StickAxis::LeftX => self.lx = value,
                    StickAxis::LeftY => self.ly = value,
                    StickAxis::RightX => self.rx = value,
                    StickAxis::RightY => self.ry = value,
                    StickAxis::DPadX => self.hx = value,
                    StickAxis::DPadY => self.hy = value,
                }
                let right = matches!(axis, StickAxis::RightX | StickAxis::RightY);
                let (x, y) = match axis {
                    StickAxis::DPadX | StickAxis::DPadY => (self.hx, self.hy),
                    StickAxis::RightX | StickAxis::RightY => (self.rx, self.ry),
                    StickAxis::LeftX | StickAxis::LeftY => (self.lx, self.ly),
                };
                self.repeater
                    .stick(right, x, y, now)
                    .map(PadEvent::Press)
            }
            RawEvent::Trigger { right, value } => {
                let held = &mut self.triggers[usize::from(right)];
                if !*held && value >= TRIGGER_ON {
                    *held = true;
                    Some(PadEvent::Press(if right { Pad::RT } else { Pad::LT }))
                } else {
                    if *held && value <= TRIGGER_OFF {
                        *held = false;
                    }
                    None
                }
            }
            RawEvent::Connected {
                name,
                family,
                plugged,
            } => {
                self.family = family;
                Some(PadEvent::Connected {
                    name,
                    family,
                    plugged,
                })
            }
            RawEvent::Disconnected { remaining } => {
                self.repeater.reset();
                self.lx = 0.;
                self.ly = 0.;
                self.rx = 0.;
                self.ry = 0.;
                self.hx = 0.;
                self.hy = 0.;
                self.triggers = [false; 2];
                if let Some((_, family)) = &remaining {
                    self.family = *family;
                }
                Some(PadEvent::Disconnected { remaining })
            }
        }
    }

    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.repeater.wait(now)
    }

    pub fn tick(&mut self, now: Instant) -> Option<PadEvent> {
        self.repeater.tick(now).map(PadEvent::Press)
    }
}

pub fn pad_from_key(ks: &Keystroke) -> Option<Pad> {
    if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
        return None;
    }
    Some(match ks.key.as_str() {
        "up" => Pad::Up,
        "down" => Pad::Down,
        "left" => Pad::Left,
        "right" => Pad::Right,
        "enter" | "space" => Pad::A,
        "escape" | "backspace" => Pad::B,
        "x" => Pad::X,
        "y" | "/" => Pad::Y,
        "[" | "pageup" => Pad::LB,
        "]" | "pagedown" => Pad::RB,
        "," => Pad::LT,
        "." => Pad::RT,
        "m" | "tab" => Pad::Start,
        "v" => Pad::Select,
        _ => return None,
    })
}

pub struct GamepadReader {
    _source: backend::Source,
}

impl GamepadReader {
    pub fn start() -> Option<(Self, UnboundedReceiver<PadEvent>)> {
        let (source, rx) = backend::start()?;
        Some((Self { _source: source }, rx))
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_paused(&self, paused: bool) {
        self._source.set_paused(paused);
    }

    pub fn rumble(&self, cue: HapticCue) {
        self._source.rumble(cue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_controller_families_from_vendor_and_name() {
        assert_eq!(GlyphFamily::detect("Generic Pad", Some(0x054c)), GlyphFamily::PlayStation);
        assert_eq!(GlyphFamily::detect("Generic Pad", Some(0x057e)), GlyphFamily::Nintendo);
        assert_eq!(GlyphFamily::detect("Generic Pad", Some(0x28de)), GlyphFamily::SteamDeck);
        assert_eq!(GlyphFamily::detect("Generic Pad", Some(0x045e)), GlyphFamily::Xbox);
        assert_eq!(GlyphFamily::detect("DualSense Wireless Controller", None), GlyphFamily::PlayStation);
        assert_eq!(GlyphFamily::detect("Wireless Controller", None), GlyphFamily::PlayStation);
        assert_eq!(GlyphFamily::detect("Nintendo Switch Pro Controller", None), GlyphFamily::Nintendo);
        assert_eq!(GlyphFamily::detect("Steam Deck Virtual Gamepad", None), GlyphFamily::SteamDeck);
        assert_eq!(GlyphFamily::detect("8BitDo Ultimate", None), GlyphFamily::Xbox);
    }

    #[test]
    fn glyph_labels_match_each_controller_family() {
        assert_eq!(GlyphFamily::Xbox.button_label(Pad::A), "A");
        assert_eq!(GlyphFamily::Xbox.button_label(Pad::Start), "≡");
        assert_eq!(GlyphFamily::Xbox.button_label(Pad::Select), "⋯");
        assert_eq!(GlyphFamily::SteamDeck.button_label(Pad::LB), "L1");
        assert_eq!(GlyphFamily::SteamDeck.button_label(Pad::RT), "R2");
        assert_eq!(GlyphFamily::SteamDeck.button_label(Pad::Start), "≡");
        assert_eq!(GlyphFamily::SteamDeck.button_label(Pad::Select), "⋯");
        assert_eq!(GlyphFamily::PlayStation.button_label(Pad::A), "✕");
        assert_eq!(GlyphFamily::PlayStation.button_label(Pad::B), "○");
        assert_eq!(GlyphFamily::PlayStation.button_label(Pad::X), "□");
        assert_eq!(GlyphFamily::PlayStation.button_label(Pad::Y), "△");
        assert_eq!(GlyphFamily::PlayStation.button_label(Pad::LB), "L1");
        assert_eq!(GlyphFamily::Nintendo.button_label(Pad::Start), "+");
        assert_eq!(GlyphFamily::Nintendo.button_label(Pad::LT), "ZL");
    }

    #[test]
    fn repeater_fires_immediately_then_repeats_at_cadence() {
        let mut rep = Repeater::default();
        let t0 = Instant::now();
        assert_eq!(rep.wait(t0), None);
        assert_eq!(rep.press(Pad::Down, t0), Pad::Down);
        assert_eq!(rep.wait(t0), Some(REPEAT_AFTER));
        assert_eq!(rep.tick(t0 + Duration::from_millis(200)), None);
        assert_eq!(rep.tick(t0 + REPEAT_AFTER), Some(Pad::Down));
        assert_eq!(rep.tick(t0 + REPEAT_AFTER + Duration::from_millis(50)), None);
        assert_eq!(rep.tick(t0 + REPEAT_AFTER + REPEAT_EVERY), Some(Pad::Down));
        rep.release(Pad::Down);
        assert_eq!(rep.wait(t0 + REPEAT_AFTER + REPEAT_EVERY), None);
    }

    #[test]
    fn stick_hysteresis_avoids_jitter_around_threshold() {
        let mut rep = Repeater::default();
        let t = Instant::now();
        assert_eq!(rep.stick(false, 0.50, 0.0, t), None);
        assert_eq!(rep.stick(false, 0.60, 0.0, t), Some(Pad::Right));
        assert_eq!(rep.stick(false, 0.45, 0.0, t), None);
        assert!(rep.wait(t).is_some());
        assert_eq!(rep.stick(false, 0.30, 0.0, t), None);
        assert_eq!(rep.wait(t), None);
    }

    #[test]
    fn translator_swaps_confirm_for_nintendo_and_resets_on_disconnect() {
        let mut tr = Translator::default();
        let t = Instant::now();
        assert_eq!(
            tr.event(
                RawEvent::Connected {
                    name: "Switch Pro Controller".into(),
                    family: GlyphFamily::Nintendo,
                    plugged: true,
                },
                t,
            ),
            Some(PadEvent::Connected {
                name: "Switch Pro Controller".into(),
                family: GlyphFamily::Nintendo,
                plugged: true,
            })
        );
        assert_eq!(
            tr.event(RawEvent::Button(PadButton::East, true), t),
            Some(PadEvent::Press(Pad::A))
        );
        assert_eq!(
            tr.event(RawEvent::Button(PadButton::East, false), t),
            Some(PadEvent::Release(Pad::A))
        );
        assert_eq!(
            tr.event(RawEvent::Button(PadButton::South, true), t),
            Some(PadEvent::Press(Pad::B))
        );
        assert_eq!(
            tr.event(RawEvent::Button(PadButton::South, false), t),
            Some(PadEvent::Release(Pad::B))
        );
        assert_eq!(
            tr.event(RawEvent::Axis(StickAxis::LeftY, 0.8), t),
            Some(PadEvent::Press(Pad::Up))
        );
        assert!(tr.wait(t).is_some());
        assert_eq!(
            tr.event(RawEvent::Disconnected { remaining: None }, t),
            Some(PadEvent::Disconnected { remaining: None })
        );
        assert_eq!(tr.wait(t), None);
    }

    #[test]
    fn analog_triggers_use_hysteresis() {
        let mut tr = Translator::default();
        let t = Instant::now();
        assert_eq!(tr.event(RawEvent::Trigger { right: true, value: 0.65 }, t), None);
        assert_eq!(
            tr.event(RawEvent::Trigger { right: true, value: 0.75 }, t),
            Some(PadEvent::Press(Pad::RT))
        );
        assert_eq!(tr.event(RawEvent::Trigger { right: true, value: 0.80 }, t), None);
        assert_eq!(tr.event(RawEvent::Trigger { right: true, value: 0.60 }, t), None);
        assert_eq!(tr.event(RawEvent::Trigger { right: true, value: 0.50 }, t), None);
        assert_eq!(
            tr.event(RawEvent::Trigger { right: true, value: 0.75 }, t),
            Some(PadEvent::Press(Pad::RT))
        );
    }

    #[test]
    fn right_stick_scrolls_faster_and_keyboard_mapping_respects_modifiers() {
        let mut rep = Repeater::default();
        let t0 = Instant::now();
        assert_eq!(rep.stick(true, 0.0, -0.8, t0), Some(Pad::ScrollDown));
        assert_eq!(rep.tick(t0 + REPEAT_AFTER), Some(Pad::ScrollDown));
        assert_eq!(
            rep.tick(t0 + REPEAT_AFTER + SCROLL_EVERY),
            Some(Pad::ScrollDown)
        );
        assert_eq!(rep.stick(true, 0.0, 0.8, t0 + REPEAT_AFTER + SCROLL_EVERY), Some(Pad::ScrollUp));

        let plain = |key: &str| Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: key.into(),
            key_char: None,
        };
        assert_eq!(pad_from_key(&plain("enter")), Some(Pad::A));
        assert_eq!(pad_from_key(&plain("escape")), Some(Pad::B));
        assert_eq!(pad_from_key(&plain("x")), Some(Pad::X));
        assert_eq!(pad_from_key(&plain("y")), Some(Pad::Y));
        assert_eq!(pad_from_key(&plain("[")), Some(Pad::LB));
        assert_eq!(pad_from_key(&plain("]")), Some(Pad::RB));
        assert_eq!(pad_from_key(&plain("m")), Some(Pad::Start));

        let mut ctrl = plain("y");
        ctrl.modifiers.control = true;
        assert_eq!(pad_from_key(&ctrl), None);
    }
}
