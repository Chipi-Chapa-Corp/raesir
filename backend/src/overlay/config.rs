use crate::storage;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayEdge {
    #[default]
    Right,
    Left,
}

impl OverlayEdge {
    pub const ALL: [Self; 2] = [Self::Right, Self::Left];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Right => "Right edge",
            Self::Left => "Left edge",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChordButton {
    #[default]
    X,
    Y,
    RB,
    LB,
    Start,
    Select,
}

impl ChordButton {
    pub const ALL: [Self; 6] = [
        Self::X,
        Self::Y,
        Self::RB,
        Self::LB,
        Self::Start,
        Self::Select,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::RB => "RB",
            Self::LB => "LB",
            Self::Start => "Start",
            Self::Select => "Select",
        }
    }
}

pub const HOTKEY_PRESETS: [&str; 4] = [
    "Ctrl+Shift+G",
    "Alt+G",
    "Shift+Tab",
    "F9",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub enabled: bool,
    pub edge: OverlayEdge,
    pub toggle_hotkey: String,
    pub gamepad_chord_enabled: bool,
    pub replay_chord_button: ChordButton,
    pub screenshot_chord_button: ChordButton,
    pub show_toasts: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            edge: OverlayEdge::Right,
            toggle_hotkey: "Ctrl+Shift+G".into(),
            gamepad_chord_enabled: true,
            replay_chord_button: ChordButton::X,
            screenshot_chord_button: ChordButton::RB,
            show_toasts: true,
        }
    }
}

impl OverlayConfig {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("overlay.json");
        fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let cleaned = self.clone().sanitized();
        storage::write_json(&data_dir.join("overlay.json"), &cleaned)
    }

    pub fn sanitized(mut self) -> Self {
        self.toggle_hotkey = self.toggle_hotkey.trim().to_owned();
        if self.toggle_hotkey.is_empty() {
            self.toggle_hotkey = "Ctrl+Shift+G".into();
        }
        if self.replay_chord_button == self.screenshot_chord_button {
            self.screenshot_chord_button = if self.replay_chord_button == ChordButton::RB {
                ChordButton::Y
            } else {
                ChordButton::RB
            };
        }
        self
    }

    pub fn trigger_summary(&self) -> String {
        if cfg!(windows) {
            if self.gamepad_chord_enabled {
                format!("{} / Back+Start", self.toggle_hotkey)
            } else {
                self.toggle_hotkey.clone()
            }
        } else if self.gamepad_chord_enabled {
            format!("Guide / {}", self.toggle_hotkey)
        } else {
            self.toggle_hotkey.clone()
        }
    }

    pub fn replay_chord_label(&self) -> String {
        if cfg!(windows) {
            format!("Back+{}", self.replay_chord_button.label())
        } else {
            format!("Guide+{}", self.replay_chord_button.label())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_config_round_trips_and_prevents_chord_collision() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = OverlayConfig {
            enabled: true,
            edge: OverlayEdge::Left,
            toggle_hotkey: "   ".into(),
            gamepad_chord_enabled: true,
            replay_chord_button: ChordButton::RB,
            screenshot_chord_button: ChordButton::RB,
            show_toasts: false,
        };
        cfg.save(dir.path()).unwrap();
        let loaded = OverlayConfig::load(dir.path());
        assert!(loaded.enabled);
        assert_eq!(loaded.edge, OverlayEdge::Left);
        assert_eq!(loaded.toggle_hotkey, "Ctrl+Shift+G");
        assert_eq!(loaded.replay_chord_button, ChordButton::RB);
        assert_ne!(loaded.replay_chord_button, loaded.screenshot_chord_button);
        assert!(!loaded.show_toasts);
    }
}
