use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const CONFIG_FILE: &str = "mangohud.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MangoHudPreset {
    #[default]
    Raesir,
    Minimal,
    Compact,
    Detailed,
    Custom,
}

impl MangoHudPreset {
    pub const ALL: [Self; 5] = [
        Self::Raesir,
        Self::Minimal,
        Self::Compact,
        Self::Detailed,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Raesir => "Raesir",
            Self::Minimal => "Minimal",
            Self::Compact => "Compact",
            Self::Detailed => "Detailed",
            Self::Custom => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HudPosition {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    TopCenter,
    BottomCenter,
}

impl HudPosition {
    pub const ALL: [Self; 6] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopCenter => "Top center",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomCenter => "Bottom center",
            Self::BottomRight => "Bottom right",
        }
    }

    pub fn mangohud_value(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopCenter => "top-center",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomCenter => "bottom-center",
            Self::BottomRight => "bottom-right",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MangoHudConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub preset: MangoHudPreset,
    #[serde(default = "default_true")]
    pub fps: bool,
    #[serde(default = "default_true")]
    pub frametime_graph: bool,
    #[serde(default = "default_true")]
    pub frametime_ms: bool,
    #[serde(default = "default_true")]
    pub cpu_stats: bool,
    #[serde(default = "default_true")]
    pub cpu_temp: bool,
    #[serde(default = "default_true")]
    pub gpu_stats: bool,
    #[serde(default = "default_true")]
    pub gpu_temp: bool,
    #[serde(default = "default_true")]
    pub vram: bool,
    #[serde(default = "default_true")]
    pub ram: bool,
    #[serde(default)]
    pub gpu_power: bool,
    #[serde(default)]
    pub cpu_power: bool,
    #[serde(default)]
    pub battery: bool,
    #[serde(default)]
    pub wine: bool,
    #[serde(default)]
    pub horizontal: bool,
    #[serde(default)]
    pub position: HudPosition,
    #[serde(default = "default_font_scale")]
    pub font_scale: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub fps_limit: Option<u32>,
    #[serde(default = "default_toggle_key")]
    pub toggle_key: String,
}

fn default_true() -> bool {
    true
}

fn default_font_scale() -> f32 {
    0.95
}

fn default_opacity() -> f32 {
    0.45
}

fn default_toggle_key() -> String {
    "Shift_R+F12".into()
}

impl Default for MangoHudConfig {
    fn default() -> Self {
        Self::from_preset(MangoHudPreset::Raesir)
    }
}

impl MangoHudConfig {
    pub fn from_preset(preset: MangoHudPreset) -> Self {
        let mut cfg = Self {
            enabled: false,
            preset,
            fps: true,
            frametime_graph: true,
            frametime_ms: true,
            cpu_stats: true,
            cpu_temp: true,
            gpu_stats: true,
            gpu_temp: true,
            vram: true,
            ram: true,
            gpu_power: false,
            cpu_power: false,
            battery: false,
            wine: false,
            horizontal: false,
            position: HudPosition::TopLeft,
            font_scale: default_font_scale(),
            opacity: default_opacity(),
            fps_limit: None,
            toggle_key: default_toggle_key(),
        };
        cfg.apply_preset(preset);
        cfg
    }

    pub fn apply_preset(&mut self, preset: MangoHudPreset) {
        self.preset = preset;
        match preset {
            MangoHudPreset::Raesir => {
                self.fps = true;
                self.frametime_graph = true;
                self.frametime_ms = true;
                self.cpu_stats = true;
                self.cpu_temp = true;
                self.gpu_stats = true;
                self.gpu_temp = true;
                self.vram = true;
                self.ram = true;
                self.gpu_power = false;
                self.cpu_power = false;
                self.battery = false;
                self.wine = false;
                self.horizontal = false;
                self.font_scale = 0.95;
                self.opacity = 0.45;
            }
            MangoHudPreset::Minimal => {
                self.fps = true;
                self.frametime_graph = false;
                self.frametime_ms = true;
                self.cpu_stats = false;
                self.cpu_temp = false;
                self.gpu_stats = false;
                self.gpu_temp = false;
                self.vram = false;
                self.ram = false;
                self.gpu_power = false;
                self.cpu_power = false;
                self.battery = false;
                self.wine = false;
                self.horizontal = false;
                self.font_scale = 0.9;
                self.opacity = 0.35;
            }
            MangoHudPreset::Compact => {
                self.fps = true;
                self.frametime_graph = false;
                self.frametime_ms = true;
                self.cpu_stats = true;
                self.cpu_temp = true;
                self.gpu_stats = true;
                self.gpu_temp = true;
                self.vram = true;
                self.ram = true;
                self.gpu_power = false;
                self.cpu_power = false;
                self.battery = false;
                self.wine = false;
                self.horizontal = true;
                self.font_scale = 0.85;
                self.opacity = 0.45;
            }
            MangoHudPreset::Detailed => {
                self.fps = true;
                self.frametime_graph = true;
                self.frametime_ms = true;
                self.cpu_stats = true;
                self.cpu_temp = true;
                self.gpu_stats = true;
                self.gpu_temp = true;
                self.vram = true;
                self.ram = true;
                self.gpu_power = true;
                self.cpu_power = true;
                self.battery = true;
                self.wine = true;
                self.horizontal = false;
                self.font_scale = 0.95;
                self.opacity = 0.55;
            }
            MangoHudPreset::Custom => {}
        }
    }

    pub fn render_conf(&self) -> String {
        let mut lines = Vec::new();
        lines.push("legacy_layout=0".into());
        lines.push(format!("position={}", self.position.mangohud_value()));
        let font_size = (22.0 * self.font_scale.clamp(0.6, 1.8)).round() as u32;
        lines.push(format!("font_size={font_size}"));
        let alpha = self.opacity.clamp(0.0, 1.0);
        lines.push(format!("background_alpha={alpha:.2}"));
        lines.push("background_color=141816".into());
        lines.push("round_corners=10".into());
        lines.push("text_color=F0F8F3".into());
        lines.push("gpu_color=9FF4BC".into());
        lines.push("cpu_color=8FD3F4".into());
        lines.push("vram_color=D8C39B".into());
        lines.push("ram_color=B5C9BF".into());
        lines.push("frametime_color=9FF4BC".into());
        lines.push("fps_color_change".into());
        lines.push("fps_value=30,60".into());
        lines.push("fps_color=FF8F8F,FFCF70,9FF4BC".into());

        if self.horizontal {
            lines.push("horizontal".into());
            lines.push("hud_no_margin".into());
            lines.push("table_columns=14".into());
        } else {
            lines.push("table_columns=3".into());
        }

        if self.fps {
            lines.push("fps".into());
        }
        if self.frametime_ms {
            lines.push("frametime".into());
        }
        if self.frametime_graph {
            lines.push("frame_timing=1".into());
        } else {
            lines.push("frame_timing=0".into());
        }
        if self.gpu_stats {
            lines.push("gpu_stats".into());
        }
        if self.gpu_temp {
            lines.push("gpu_temp".into());
        }
        if self.gpu_power {
            lines.push("gpu_power".into());
        }
        if self.cpu_stats {
            lines.push("cpu_stats".into());
        }
        if self.cpu_temp {
            lines.push("cpu_temp".into());
        }
        if self.cpu_power {
            lines.push("cpu_power".into());
        }
        if self.vram {
            lines.push("vram".into());
        }
        if self.ram {
            lines.push("ram".into());
        }
        if self.battery {
            lines.push("battery".into());
        }
        if self.wine {
            lines.push("wine".into());
        }
        if let Some(limit) = self.fps_limit.filter(|&v| v > 0) {
            lines.push(format!("fps_limit={limit}"));
        }
        if !self.toggle_key.trim().is_empty() {
            lines.push(format!("toggle_hud={}", self.toggle_key.trim()));
        }
        lines.push(String::new());
        lines.join("\n")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MangoHudGameMode {
    #[default]
    Global,
    Enabled,
    Disabled,
}

impl MangoHudGameMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Enabled => "On",
            Self::Disabled => "Off",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MangoHudGameOverride {
    #[serde(default)]
    pub mode: MangoHudGameMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<MangoHudPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<HudPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_scale: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
}

impl MangoHudGameOverride {
    pub fn resolve(
        &self,
        global: &MangoHudConfig,
        fps_limit_override: Option<u32>,
    ) -> Option<MangoHudConfig> {
        let enabled = match self.mode {
            MangoHudGameMode::Global => global.enabled,
            MangoHudGameMode::Enabled => true,
            MangoHudGameMode::Disabled => false,
        };
        if !enabled {
            return None;
        }
        let mut effective = global.clone();
        effective.enabled = true;
        if let Some(preset) = self.preset {
            effective.apply_preset(preset);
        }
        if let Some(pos) = self.position {
            effective.position = pos;
        }
        if let Some(scale) = self.font_scale {
            effective.font_scale = scale;
        }
        if let Some(opacity) = self.opacity {
            effective.opacity = opacity;
        }
        if let Some(limit) = fps_limit_override.filter(|&v| v > 0) {
            effective.fps_limit = Some(limit);
        }
        Some(effective)
    }
}

#[derive(Clone)]
pub struct MangoHudStore {
    data_dir: PathBuf,
    config: Arc<Mutex<MangoHudConfig>>,
}

impl MangoHudStore {
    pub fn new(data_dir: &Path) -> Self {
        let config = std::fs::read_to_string(data_dir.join(CONFIG_FILE))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            data_dir: data_dir.to_path_buf(),
            config: Arc::new(Mutex::new(config)),
        }
    }

    pub fn config(&self) -> MangoHudConfig {
        self.config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_config(&self, cfg: MangoHudConfig) -> Result<(), String> {
        {
            let mut slot = self.config.lock().unwrap_or_else(|e| e.into_inner());
            *slot = cfg.clone();
        }
        crate::storage::write_json(&self.data_dir.join(CONFIG_FILE), &cfg)?;
        self.write_global_conf(&cfg)?;
        Ok(())
    }

    pub fn write_global_conf(&self, cfg: &MangoHudConfig) -> Result<PathBuf, String> {
        let dir = self.data_dir.join("mangohud");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("global.conf");
        std::fs::write(&path, cfg.render_conf()).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn write_game_conf(
        &self,
        game_key: &str,
        override_cfg: &MangoHudGameOverride,
        fps_limit_override: Option<u32>,
    ) -> Result<Option<PathBuf>, String> {
        let global = self.config();
        let Some(effective) = override_cfg.resolve(&global, fps_limit_override) else {
            return Ok(None);
        };
        let dir = self.data_dir.join("mangohud/games");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = format!("{}.conf", crate::proton::prefixes::sanitize_key(game_key));
        let path = dir.join(file);
        std::fs::write(&path, effective.render_conf()).map_err(|e| e.to_string())?;
        Ok(Some(path))
    }
}

pub fn available() -> bool {
    if crate::discovery::program("mangohud").is_some() {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        let layer_dirs = [
            "/usr/share/vulkan/implicit_layer.d",
            "/usr/local/share/vulkan/implicit_layer.d",
            "/etc/vulkan/implicit_layer.d",
        ];
        let manifests = ["MangoHud.x86_64.json", "MangoHud.json"];
        if layer_dirs
            .iter()
            .any(|dir| manifests.iter().any(|m| Path::new(dir).join(m).is_file()))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_raesir_preset_renders_clean_translucent_config() {
        let cfg = MangoHudConfig::default();
        assert!(!cfg.enabled);
        let text = cfg.render_conf();
        assert!(text.contains("legacy_layout=0"));
        assert!(text.contains("background_color=141816"));
        assert!(text.contains("background_alpha=0.45"));
        assert!(text.contains("round_corners=10"));
        assert!(text.contains("fps\n"));
        assert!(text.contains("frame_timing=1"));
        assert!(text.contains("frametime\n"));
        assert!(text.contains("gpu_stats"));
        assert!(text.contains("gpu_temp"));
        assert!(text.contains("cpu_stats"));
        assert!(text.contains("cpu_temp"));
        assert!(text.contains("vram"));
        assert!(text.contains("ram"));
    }

    #[test]
    fn per_game_override_respects_mode_and_overrides_and_writes_managed_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = MangoHudStore::new(dir.path());

        let off_global = MangoHudGameOverride::default();
        assert!(store.write_game_conf("steam:42", &off_global, None).unwrap().is_none());

        let forced_on = MangoHudGameOverride {
            mode: MangoHudGameMode::Enabled,
            preset: Some(MangoHudPreset::Compact),
            position: Some(HudPosition::TopRight),
            font_scale: Some(1.1),
            opacity: Some(0.6),
        };
        let conf_path = store
            .write_game_conf("steam:42", &forced_on, Some(120))
            .unwrap()
            .unwrap();
        let text = std::fs::read_to_string(&conf_path).unwrap();
        assert!(text.contains("position=top-right"));
        assert!(text.contains("horizontal"));
        assert!(text.contains("background_alpha=0.60"));
        assert!(text.contains("fps_limit=120"));

        let mut global = store.config();
        global.enabled = true;
        store.set_config(global).unwrap();
        let reloaded = MangoHudStore::new(dir.path());
        assert!(reloaded.config().enabled);

        let forced_off = MangoHudGameOverride {
            mode: MangoHudGameMode::Disabled,
            ..Default::default()
        };
        assert!(
            reloaded
                .write_game_conf("steam:42", &forced_off, None)
                .unwrap()
                .is_none()
        );
    }
}
