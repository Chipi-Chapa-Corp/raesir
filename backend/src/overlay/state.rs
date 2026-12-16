use super::config::ChordButton;
use crate::player_stats::{Achievement, PlayerStats};
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamepadButton {
    A,
    B,
    X,
    Y,
    LB,
    RB,
    Start,
    Select,
    Up,
    Down,
    Left,
    Right,
    Guide,
}

impl From<ChordButton> for GamepadButton {
    fn from(button: ChordButton) -> Self {
        match button {
            ChordButton::X => Self::X,
            ChordButton::Y => Self::Y,
            ChordButton::RB => Self::RB,
            ChordButton::LB => Self::LB,
            ChordButton::Start => Self::Start,
            ChordButton::Select => Self::Select,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayEvent {
    Open,
    Close,
    SaveReplay,
    Screenshot,
    VolumeStep(i8),
    Navigate(GamepadButton),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrabAction {
    None,
    Grab,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputOptions {
    pub replay_button: GamepadButton,
    pub screenshot_button: GamepadButton,
    pub use_back_start_chord: bool,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self {
            replay_button: GamepadButton::X,
            screenshot_button: GamepadButton::RB,
            use_back_start_chord: cfg!(windows),
        }
    }
}

#[derive(Debug)]
pub struct OverlayInputCore {
    options: InputOptions,
    open: bool,
    guide_held: bool,
    guide_used_as_chord: bool,
    select_held: bool,
    start_held: bool,
    back_start_triggered: bool,
}

impl OverlayInputCore {
    pub fn new(options: InputOptions) -> Self {
        Self {
            options,
            open: false,
            guide_held: false,
            guide_used_as_chord: false,
            select_held: false,
            start_held: false,
            back_start_triggered: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_options(&mut self, options: InputOptions) {
        self.options = options;
    }

    pub fn force_open(&mut self) -> GrabAction {
        if self.open {
            return GrabAction::None;
        }
        self.open = true;
        GrabAction::Grab
    }

    pub fn force_close(&mut self) -> GrabAction {
        if !self.open {
            return GrabAction::None;
        }
        self.open = false;
        GrabAction::Release
    }

    pub fn handle_button(
        &mut self,
        button: GamepadButton,
        pressed: bool,
    ) -> (Vec<OverlayEvent>, GrabAction) {
        let mut events = Vec::new();
        let mut grab = GrabAction::None;

        if button == GamepadButton::Guide {
            if pressed {
                self.guide_held = true;
                self.guide_used_as_chord = false;
            } else if self.guide_held {
                self.guide_held = false;
                if !self.guide_used_as_chord {
                    self.open = !self.open;
                    if self.open {
                        events.push(OverlayEvent::Open);
                        grab = GrabAction::Grab;
                    } else {
                        events.push(OverlayEvent::Close);
                        grab = GrabAction::Release;
                    }
                }
            }
            return (events, grab);
        }

        if self.options.use_back_start_chord
            && matches!(button, GamepadButton::Select | GamepadButton::Start)
        {
            match button {
                GamepadButton::Select => self.select_held = pressed,
                GamepadButton::Start => self.start_held = pressed,
                _ => {}
            }
            if self.select_held && self.start_held {
                if !self.back_start_triggered {
                    self.back_start_triggered = true;
                    self.open = !self.open;
                    if self.open {
                        events.push(OverlayEvent::Open);
                        grab = GrabAction::Grab;
                    } else {
                        events.push(OverlayEvent::Close);
                        grab = GrabAction::Release;
                    }
                }
                return (events, grab);
            } else if !self.select_held && !self.start_held {
                self.back_start_triggered = false;
            }
        }

        if self.guide_held && pressed {
            if button == self.options.replay_button {
                self.guide_used_as_chord = true;
                events.push(OverlayEvent::SaveReplay);
                return (events, grab);
            }
            if button == self.options.screenshot_button {
                self.guide_used_as_chord = true;
                events.push(OverlayEvent::Screenshot);
                return (events, grab);
            }
            if button == GamepadButton::Up {
                self.guide_used_as_chord = true;
                events.push(OverlayEvent::VolumeStep(1));
                return (events, grab);
            }
            if button == GamepadButton::Down {
                self.guide_used_as_chord = true;
                events.push(OverlayEvent::VolumeStep(-1));
                return (events, grab);
            }
        }

        if self.open && pressed {
            if button == GamepadButton::B {
                self.open = false;
                events.push(OverlayEvent::Close);
                grab = GrabAction::Release;
            } else {
                events.push(OverlayEvent::Navigate(button));
            }
        }

        (events, grab)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastKind {
    ReplaySaved,
    AchievementUnlocked,
    ScreenshotSaved,
    NoteSaved,
    FriendMessage,
    GameInvite,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayToast {
    pub id: u64,
    pub kind: ToastKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub created_at: Instant,
    pub ttl: Duration,
}

#[derive(Debug)]
pub struct ToastQueue {
    next_id: u64,
    max_visible: usize,
    items: VecDeque<OverlayToast>,
}

impl Default for ToastQueue {
    fn default() -> Self {
        Self::new(3)
    }
}

impl ToastQueue {
    pub fn new(max_visible: usize) -> Self {
        Self {
            next_id: 1,
            max_visible: max_visible.max(1),
            items: VecDeque::new(),
        }
    }

    pub fn push(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        subtitle: Option<String>,
        now: Instant,
    ) -> u64 {
        let title = title.into();
        let ttl = match kind {
            ToastKind::AchievementUnlocked | ToastKind::FriendMessage => Duration::from_secs(6),
            ToastKind::GameInvite => Duration::from_secs(10),
            ToastKind::ReplaySaved | ToastKind::ScreenshotSaved => Duration::from_secs(4),
            ToastKind::NoteSaved => Duration::from_secs(3),
            ToastKind::Error => Duration::from_secs(5),
        };
        let id = self.next_id;
        self.next_id += 1;
        self.items.push_back(OverlayToast {
            id,
            kind,
            title,
            subtitle,
            created_at: now,
            ttl,
        });
        while self.items.len() > self.max_visible {
            self.items.pop_front();
        }
        id
    }

    pub fn prune(&mut self, now: Instant) -> bool {
        let before = self.items.len();
        self.items
            .retain(|toast| now.saturating_duration_since(toast.created_at) < toast.ttl);
        self.items.len() != before
    }

    pub fn visible(&self) -> Vec<OverlayToast> {
        self.items.iter().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

pub fn diff_unlocked_achievements<'a>(
    previous: Option<&PlayerStats>,
    current: &'a PlayerStats,
) -> Vec<&'a Achievement> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    let prev_unlocked: HashSet<&str> = previous
        .achievements
        .iter()
        .filter(|a| a.unlocked)
        .map(|a| a.id.as_str())
        .collect();
    current
        .achievements
        .iter()
        .filter(|a| a.unlocked && !prev_unlocked.contains(a.id.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_tap_toggles_overlay_and_chords_do_not_toggle() {
        let mut core = OverlayInputCore::new(InputOptions {
            replay_button: GamepadButton::X,
            screenshot_button: GamepadButton::RB,
            use_back_start_chord: false,
        });

        let (ev, grab) = core.handle_button(GamepadButton::Guide, true);
        assert!(ev.is_empty());
        assert_eq!(grab, GrabAction::None);

        let (ev, grab) = core.handle_button(GamepadButton::Guide, false);
        assert_eq!(ev, vec![OverlayEvent::Open]);
        assert_eq!(grab, GrabAction::Grab);
        assert!(core.is_open());

        let (ev, grab) = core.handle_button(GamepadButton::B, true);
        assert_eq!(ev, vec![OverlayEvent::Close]);
        assert_eq!(grab, GrabAction::Release);
        assert!(!core.is_open());

        assert!(core.handle_button(GamepadButton::Guide, true).0.is_empty());
        let (ev, grab) = core.handle_button(GamepadButton::X, true);
        assert_eq!(ev, vec![OverlayEvent::SaveReplay]);
        assert_eq!(grab, GrabAction::None);
        let (ev, grab) = core.handle_button(GamepadButton::Guide, false);
        assert!(ev.is_empty());
        assert_eq!(grab, GrabAction::None);
        assert!(!core.is_open());

        core.handle_button(GamepadButton::Guide, true);
        let (ev, _) = core.handle_button(GamepadButton::RB, true);
        assert_eq!(ev, vec![OverlayEvent::Screenshot]);
        let (ev, _) = core.handle_button(GamepadButton::Up, true);
        assert_eq!(ev, vec![OverlayEvent::VolumeStep(1)]);
        core.handle_button(GamepadButton::Guide, false);
        assert!(!core.is_open());
    }

    #[test]
    fn windows_back_start_chord_toggles_overlay() {
        let mut core = OverlayInputCore::new(InputOptions {
            use_back_start_chord: true,
            ..Default::default()
        });
        assert!(core.handle_button(GamepadButton::Select, true).0.is_empty());
        let (ev, grab) = core.handle_button(GamepadButton::Start, true);
        assert_eq!(ev, vec![OverlayEvent::Open]);
        assert_eq!(grab, GrabAction::Grab);
        core.handle_button(GamepadButton::Start, false);
        core.handle_button(GamepadButton::Select, false);

        core.handle_button(GamepadButton::Start, true);
        let (ev, grab) = core.handle_button(GamepadButton::Select, true);
        assert_eq!(ev, vec![OverlayEvent::Close]);
        assert_eq!(grab, GrabAction::Release);
    }

    #[test]
    fn toast_queue_caps_visible_items_and_prunes_expired_toasts() {
        let mut queue = ToastQueue::new(2);
        let t0 = Instant::now();
        queue.push(ToastKind::NoteSaved, "Note saved", None, t0);
        queue.push(
            ToastKind::ReplaySaved,
            "Replay saved",
            Some("30s · HEVC".into()),
            t0 + Duration::from_secs(1),
        );
        queue.push(
            ToastKind::AchievementUnlocked,
            "First Blood",
            Some("Unlocked".into()),
            t0 + Duration::from_secs(2),
        );
        assert_eq!(queue.visible().len(), 2);
        assert_eq!(queue.visible()[0].kind, ToastKind::ReplaySaved);
        assert_eq!(queue.visible()[1].kind, ToastKind::AchievementUnlocked);

        assert!(queue.prune(t0 + Duration::from_secs(6)));
        assert_eq!(queue.visible().len(), 1);
        assert_eq!(queue.visible()[0].kind, ToastKind::AchievementUnlocked);
        assert!(queue.prune(t0 + Duration::from_secs(10)));
        assert!(queue.is_empty());
    }

    #[test]
    fn detects_newly_unlocked_achievements_for_toasts() {
        let prev = PlayerStats {
            achievements: vec![
                Achievement {
                    id: "a1".into(),
                    name: "Intro".into(),
                    unlocked: true,
                    ..Default::default()
                },
                Achievement {
                    id: "a2".into(),
                    name: "Boss".into(),
                    unlocked: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let next = PlayerStats {
            achievements: vec![
                Achievement {
                    id: "a1".into(),
                    name: "Intro".into(),
                    unlocked: true,
                    ..Default::default()
                },
                Achievement {
                    id: "a2".into(),
                    name: "Boss".into(),
                    unlocked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(diff_unlocked_achievements(None, &next).is_empty());
        let newly = diff_unlocked_achievements(Some(&prev), &next);
        assert_eq!(newly.len(), 1);
        assert_eq!(newly[0].id, "a2");
    }
}
