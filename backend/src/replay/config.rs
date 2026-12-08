use crate::storage;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const MIN_DURATION_SECS: u32 = 10;
pub const MAX_DURATION_SECS: u32 = 600;
pub const MIN_BITRATE_KBPS: u32 = 2_000;
pub const MAX_BITRATE_KBPS: u32 = 150_000;
pub const ALLOWED_FPS: [u32; 4] = [30, 60, 90, 120];
pub const DURATION_PRESETS: [u32; 6] = [15, 30, 60, 120, 180, 300];
pub const AUDIO_BITRATE_PRESETS: [u32; 4] = [128, 192, 256, 320];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayCodec {
    H264,
    #[default]
    Hevc,
    Av1,
    Lossless,
}

impl ReplayCodec {
    pub const ALL: [Self; 4] = [Self::H264, Self::Hevc, Self::Av1, Self::Lossless];
    pub const HARDWARE_LOSSY: [Self; 3] = [Self::Hevc, Self::H264, Self::Av1];

    pub const fn as_gsr_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
            Self::Lossless => "hevc",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Av1 => "AV1",
            Self::Lossless => "Lossless",
        }
    }

    pub const fn is_lossless(self) -> bool {
        matches!(self, Self::Lossless)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayContainer {
    #[default]
    Mp4,
    Mkv,
}

impl ReplayContainer {
    pub const ALL: [Self; 2] = [Self::Mp4, Self::Mkv];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayEncoder {
    #[default]
    Auto,
    Native,
    Vulkan,
}

impl ReplayEncoder {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Native, Self::Vulkan];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Native => "NVENC / VA-API",
            Self::Vulkan => "Vulkan Video",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayResolution {
    Native,
    #[default]
    P1440,
    P1080,
    P720,
}

impl ReplayResolution {
    pub const ALL: [Self; 4] = [Self::Native, Self::P1440, Self::P1080, Self::P720];

    pub const fn limit(self) -> Option<(u32, u32)> {
        match self {
            Self::Native => None,
            Self::P1440 => Some((2560, 1440)),
            Self::P1080 => Some((1920, 1080)),
            Self::P720 => Some((1280, 720)),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::P1440 => "1440p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayQuality {
    Low,
    #[default]
    Balanced,
    High,
    Ultra,
    Lossless,
}

impl ReplayQuality {
    pub const ALL: [Self; 5] = [
        Self::Low,
        Self::Balanced,
        Self::High,
        Self::Ultra,
        Self::Lossless,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Balanced => "Balanced",
            Self::High => "High",
            Self::Ultra => "Ultra",
            Self::Lossless => "Lossless",
        }
    }

    pub const fn is_lossless(self) -> bool {
        matches!(self, Self::Lossless)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayAudio {
    #[default]
    Game,
    All,
    Off,
}

impl ReplayAudio {
    pub const ALL: [Self; 3] = [Self::Game, Self::All, Self::Off];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Game => "Game only",
            Self::All => "All audio",
            Self::Off => "Off",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayStorage {
    #[default]
    Ram,
    Disk,
}

impl ReplayStorage {
    pub const ALL: [Self; 2] = [Self::Ram, Self::Disk];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ram => "ram",
            Self::Disk => "disk",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ram => "RAM",
            Self::Disk => "Disk",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayOptions {
    pub duration_secs: u32,
    pub fps: u32,
    pub resolution: ReplayResolution,
    pub codec: ReplayCodec,
    pub container: ReplayContainer,
    pub encoder: ReplayEncoder,
    pub quality: ReplayQuality,
    pub custom_bitrate_kbps: Option<u32>,
    pub audio: ReplayAudio,
    pub audio_bitrate_kbps: u32,
    pub microphone: bool,
    pub storage: ReplayStorage,
    pub save_dir: Option<PathBuf>,
    pub overlay_trim_margin_secs: u32,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            duration_secs: 30,
            fps: 60,
            resolution: ReplayResolution::P1440,
            codec: ReplayCodec::Hevc,
            container: ReplayContainer::Mp4,
            encoder: ReplayEncoder::Auto,
            quality: ReplayQuality::Balanced,
            custom_bitrate_kbps: None,
            audio: ReplayAudio::Game,
            audio_bitrate_kbps: 128,
            microphone: false,
            storage: ReplayStorage::Ram,
            save_dir: None,
            overlay_trim_margin_secs: 5,
        }
    }
}

impl ReplayOptions {
    pub fn sanitized(mut self) -> Self {
        self.duration_secs = self
            .duration_secs
            .clamp(MIN_DURATION_SECS, MAX_DURATION_SECS);
        if !ALLOWED_FPS.contains(&self.fps) {
            self.fps = ALLOWED_FPS
                .into_iter()
                .min_by_key(|&preset| preset.abs_diff(self.fps))
                .unwrap_or(60);
        }
        if !AUDIO_BITRATE_PRESETS.contains(&self.audio_bitrate_kbps) {
            self.audio_bitrate_kbps = AUDIO_BITRATE_PRESETS
                .into_iter()
                .min_by_key(|&preset| preset.abs_diff(self.audio_bitrate_kbps))
                .unwrap_or(128);
        }
        self.custom_bitrate_kbps = self
            .custom_bitrate_kbps
            .map(|kbps| kbps.clamp(MIN_BITRATE_KBPS, MAX_BITRATE_KBPS));
        self.overlay_trim_margin_secs = self.overlay_trim_margin_secs.min(60);
        self
    }

    pub fn is_lossless(&self) -> bool {
        self.codec.is_lossless() || self.quality.is_lossless()
    }

    pub fn effective_container(&self) -> ReplayContainer {
        if self.is_lossless() && self.codec.is_lossless() {
            ReplayContainer::Mkv
        } else {
            self.container
        }
    }

    pub fn resolved_save_dir(&self, fallback_root: &Path) -> PathBuf {
        self.save_dir
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| fallback_root.join("captures"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameReplayOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<ReplayResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<ReplayCodec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<ReplayContainer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoder: Option<ReplayEncoder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<ReplayQuality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_bitrate_kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<ReplayAudio>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_bitrate_kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub microphone: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage: Option<ReplayStorage>,
}

impl GameReplayOverride {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnableSource {
    Global,
    GameOverride,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveReplayConfig {
    pub enabled: bool,
    pub source: EnableSource,
    pub options: ReplayOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayConfig {
    pub enabled: bool,
    pub save_hotkey: String,
    pub options: ReplayOptions,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub per_game: BTreeMap<String, GameReplayOverride>,
}

impl Default for ReplayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            save_hotkey: "Alt+F10".into(),
            options: ReplayOptions::default(),
            per_game: BTreeMap::new(),
        }
    }
}

impl ReplayConfig {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("replay.json");
        fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let cleaned = self.clone().sanitized();
        storage::write_json(&data_dir.join("replay.json"), &cleaned)
    }

    pub fn sanitized(mut self) -> Self {
        self.options = self.options.sanitized();
        self.save_hotkey = self.save_hotkey.trim().to_owned();
        if self.save_hotkey.is_empty() {
            self.save_hotkey = "Alt+F10".into();
        }
        self.per_game.retain(|k, v| !k.is_empty() && !v.is_empty());
        self
    }

    pub fn game_override(&self, game_key: &str) -> GameReplayOverride {
        self.per_game.get(game_key).cloned().unwrap_or_default()
    }

    pub fn set_game_override(&mut self, game_key: String, override_cfg: GameReplayOverride) {
        if override_cfg.is_empty() {
            self.per_game.remove(&game_key);
        } else {
            self.per_game.insert(game_key, override_cfg);
        }
    }

    pub fn resolve_for_game(&self, game_key: &str) -> EffectiveReplayConfig {
        let Some(ov) = self.per_game.get(game_key) else {
            return EffectiveReplayConfig {
                enabled: self.enabled,
                source: EnableSource::Global,
                options: self.options.clone().sanitized(),
            };
        };
        let (enabled, source) = match ov.enabled {
            Some(flag) => (flag, EnableSource::GameOverride),
            None => (self.enabled, EnableSource::Global),
        };
        let mut options = self.options.clone();
        if let Some(v) = ov.duration_secs {
            options.duration_secs = v;
        }
        if let Some(v) = ov.fps {
            options.fps = v;
        }
        if let Some(v) = ov.resolution {
            options.resolution = v;
        }
        if let Some(v) = ov.codec {
            options.codec = v;
        }
        if let Some(v) = ov.container {
            options.container = v;
        }
        if let Some(v) = ov.encoder {
            options.encoder = v;
        }
        if let Some(v) = ov.quality {
            options.quality = v;
        }
        if let Some(v) = ov.custom_bitrate_kbps {
            options.custom_bitrate_kbps = Some(v);
        }
        if let Some(v) = ov.audio {
            options.audio = v;
        }
        if let Some(v) = ov.audio_bitrate_kbps {
            options.audio_bitrate_kbps = v;
        }
        if let Some(v) = ov.microphone {
            options.microphone = v;
        }
        if let Some(v) = ov.storage {
            options.storage = v;
        }
        EffectiveReplayConfig {
            enabled,
            source,
            options: options.sanitized(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_sanitize_clamps_bounds_and_snaps_fps() {
        let opts = ReplayOptions {
            duration_secs: 9999,
            fps: 75,
            audio_bitrate_kbps: 200,
            custom_bitrate_kbps: Some(500),
            overlay_trim_margin_secs: 120,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(opts.duration_secs, MAX_DURATION_SECS);
        assert_eq!(opts.fps, 60);
        assert_eq!(opts.audio_bitrate_kbps, 192);
        assert_eq!(opts.custom_bitrate_kbps, Some(MIN_BITRATE_KBPS));
        assert_eq!(opts.overlay_trim_margin_secs, 60);

        let low = ReplayOptions {
            duration_secs: 1,
            fps: 110,
            custom_bitrate_kbps: Some(999_999),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(low.duration_secs, MIN_DURATION_SECS);
        assert_eq!(low.fps, 120);
        assert_eq!(low.custom_bitrate_kbps, Some(MAX_BITRATE_KBPS));
    }

    #[test]
    fn per_game_overrides_merge_and_precede_global_settings() {
        let mut cfg = ReplayConfig {
            enabled: false,
            options: ReplayOptions {
                duration_secs: 30,
                fps: 60,
                codec: ReplayCodec::Hevc,
                storage: ReplayStorage::Ram,
                ..Default::default()
            },
            ..Default::default()
        };

        let inherited = cfg.resolve_for_game("steam:440");
        assert!(!inherited.enabled);
        assert_eq!(inherited.source, EnableSource::Global);
        assert_eq!(inherited.options.duration_secs, 30);

        cfg.set_game_override(
            "steam:440".into(),
            GameReplayOverride {
                enabled: Some(true),
                duration_secs: Some(90),
                codec: Some(ReplayCodec::Lossless),
                storage: Some(ReplayStorage::Disk),
                microphone: Some(true),
                ..Default::default()
            },
        );

        let resolved = cfg.resolve_for_game("steam:440");
        assert!(resolved.enabled);
        assert_eq!(resolved.source, EnableSource::GameOverride);
        assert_eq!(resolved.options.duration_secs, 90);
        assert_eq!(resolved.options.fps, 60);
        assert_eq!(resolved.options.codec, ReplayCodec::Lossless);
        assert!(resolved.options.is_lossless());
        assert_eq!(resolved.options.effective_container(), ReplayContainer::Mkv);
        assert_eq!(resolved.options.storage, ReplayStorage::Disk);
        assert!(resolved.options.microphone);

        cfg.enabled = true;
        cfg.set_game_override(
            "steam:730".into(),
            GameReplayOverride {
                enabled: Some(false),
                ..Default::default()
            },
        );
        let disabled = cfg.resolve_for_game("steam:730");
        assert!(!disabled.enabled);
        assert_eq!(disabled.source, EnableSource::GameOverride);
    }

    #[test]
    fn config_round_trips_on_disk_and_prunes_empty_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = ReplayConfig {
            enabled: true,
            save_hotkey: "Ctrl+Shift+R".into(),
            options: ReplayOptions {
                duration_secs: 60,
                fps: 120,
                quality: ReplayQuality::Lossless,
                storage: ReplayStorage::Disk,
                ..Default::default()
            },
            ..Default::default()
        };
        cfg.per_game
            .insert("empty".into(), GameReplayOverride::default());
        cfg.set_game_override(
            "steam:1245620".into(),
            GameReplayOverride {
                enabled: Some(true),
                fps: Some(60),
                ..Default::default()
            },
        );
        cfg.save(dir.path()).unwrap();

        let loaded = ReplayConfig::load(dir.path());
        assert!(loaded.enabled);
        assert_eq!(loaded.save_hotkey, "Ctrl+Shift+R");
        assert_eq!(loaded.options.duration_secs, 60);
        assert_eq!(loaded.options.fps, 120);
        assert_eq!(loaded.options.quality, ReplayQuality::Lossless);
        assert!(!loaded.per_game.contains_key("empty"));
        assert_eq!(loaded.per_game["steam:1245620"].fps, Some(60));
    }
}
