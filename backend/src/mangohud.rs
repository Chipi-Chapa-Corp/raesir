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

    pub fn render_inline_env(&self) -> String {
        self.render_conf()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(",")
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

    pub fn resolve_game_config(
        &self,
        override_cfg: &MangoHudGameOverride,
        fps_limit_override: Option<u32>,
    ) -> Option<MangoHudConfig> {
        let global = self.config();
        override_cfg.resolve(&global, fps_limit_override)
    }

    pub fn write_game_conf(
        &self,
        game_key: &str,
        override_cfg: &MangoHudGameOverride,
        fps_limit_override: Option<u32>,
    ) -> Result<Option<PathBuf>, String> {
        let Some(effective) = self.resolve_game_config(override_cfg, fps_limit_override) else {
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

pub fn managed_root(data_dir: &Path) -> PathBuf {
    data_dir.join("tools/mangohud")
}

pub fn managed_binary(data_dir: &Path) -> Option<PathBuf> {
    let root = managed_root(data_dir);
    let bin = root.join("usr/bin/mangohud");
    if bin.is_file() {
        ensure_managed_lib_layout(&root);
        Some(bin)
    } else {
        None
    }
}

#[cfg(unix)]
fn ensure_managed_lib_layout(root: &Path) {
    use std::os::unix::fs::symlink;

    let lib_root = root.join("usr/lib/mangohud");
    let has_64 = lib_root.join("lib64").is_dir();
    let has_32 = lib_root.join("lib32").is_dir();
    if !has_64 && !has_32 {
        return;
    }
    let lib_dir = lib_root.join("lib");
    if std::fs::create_dir_all(&lib_dir).is_err() {
        return;
    }
    let link = |dest: PathBuf, target: &str| {
        if std::fs::symlink_metadata(&dest).is_err() {
            let _ = symlink(target, dest);
        }
    };
    if has_64 {
        link(lib_dir.join("x86_64-linux-gnu"), "../lib64");
    }
    if has_32 {
        link(lib_dir.join("i386-linux-gnu"), "../lib32");
        if let Ok(entries) = std::fs::read_dir(lib_root.join("lib32")) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if let Some(name_str) = name.to_str()
                    && name_str.ends_with(".so")
                {
                    link(lib_dir.join(name_str), &format!("../lib32/{name_str}"));
                }
            }
        }
    }
}

#[cfg(not(unix))]
fn ensure_managed_lib_layout(_root: &Path) {}

pub fn managed_layer_dir(data_dir: &Path) -> Option<PathBuf> {
    let dir = managed_root(data_dir).join("usr/share/vulkan/implicit_layer.d");
    dir.join("MangoHud.x86_64.json").is_file().then_some(dir)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MangoHudInstallState {
    NotInstalled,
    System,
    Managed,
}

impl MangoHudInstallState {
    pub fn available(self) -> bool {
        !matches!(self, Self::NotInstalled)
    }
}

pub fn detect_state(data_dir: &Path) -> MangoHudInstallState {
    if managed_binary(data_dir).is_some() {
        return MangoHudInstallState::Managed;
    }
    if available() {
        return MangoHudInstallState::System;
    }
    MangoHudInstallState::NotInstalled
}

pub fn available() -> bool {
    if crate::discovery::program("mangohud").is_some() {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        if Path::new("/run/host/usr/bin/mangohud").is_file() {
            return true;
        }
        let mut layer_dirs: Vec<PathBuf> = vec![
            PathBuf::from("/usr/share/vulkan/implicit_layer.d"),
            PathBuf::from("/usr/local/share/vulkan/implicit_layer.d"),
            PathBuf::from("/etc/vulkan/implicit_layer.d"),
            PathBuf::from("/run/host/usr/share/vulkan/implicit_layer.d"),
        ];
        if let Some(home) = crate::platform::home() {
            layer_dirs.push(home.join(".local/share/vulkan/implicit_layer.d"));
        }
        let manifests = ["MangoHud.x86_64.json", "MangoHud.json"];
        if layer_dirs
            .iter()
            .any(|dir| manifests.iter().any(|m| dir.join(m).is_file()))
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
pub fn install_managed(data_dir: &Path) -> Result<PathBuf, String> {
    use flate2::read::GzDecoder;
    use std::{fs, io::Cursor, time::Duration};
    use tar::Archive;

    let client = crate::http::client()?;
    let release: serde_json::Value = client
        .get("https://api.github.com/repos/flightlessmango/MangoHud/releases/latest")
        .timeout(Duration::from_secs(300))
        .header(reqwest::header::USER_AGENT, "raesir")
        .send()
        .map_err(|e| format!("Could not check MangoHud release: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Could not check MangoHud release: {e}"))?
        .json()
        .map_err(|e| format!("Invalid MangoHud release metadata: {e}"))?;

    let asset_url = release
        .get("assets")
        .and_then(|v| v.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|a| {
                let name = a.get("name")?.as_str()?;
                let url = a.get("browser_download_url")?.as_str()?;
                if name.ends_with(".tar.gz") && !name.contains("Source") {
                    Some(url.to_owned())
                } else {
                    None
                }
            })
        })
        .ok_or("Could not find prebuilt MangoHud Linux archive in latest GitHub release")?;

    let bytes = client
        .get(&asset_url)
        .timeout(Duration::from_secs(300))
        .header(reqwest::header::USER_AGENT, "raesir")
        .send()
        .map_err(|e| format!("Could not download MangoHud: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Could not download MangoHud: {e}"))?
        .bytes()
        .map_err(|e| format!("Could not read MangoHud download: {e}"))?;

    let mut outer = Archive::new(GzDecoder::new(Cursor::new(&bytes)));
    let mut inner_tar = Vec::new();
    for entry in outer.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?;
        if path.extension().and_then(|e| e.to_str()) == Some("tar") {
            std::io::Read::read_to_end(&mut entry, &mut inner_tar).map_err(|e| e.to_string())?;
            break;
        }
    }
    if inner_tar.is_empty() {
        return Err("MangoHud release archive did not contain MangoHud-package.tar".into());
    }

    let root = managed_root(data_dir);
    let staging = data_dir.join("tools/mangohud.staging");
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    let mut inner = Archive::new(Cursor::new(&inner_tar));
    inner.unpack(&staging).map_err(|e| format!("Could not extract MangoHud: {e}"))?;

    let root_str = root.to_string_lossy();
    let lib_replacement = format!("{root_str}/usr/lib/mangohud");

    let layer_dir = staging.join("usr/share/vulkan/implicit_layer.d");
    for manifest in ["MangoHud.x86_64.json", "MangoHud.x86.json"] {
        let path = layer_dir.join(manifest);
        if let Ok(text) = fs::read_to_string(&path) {
            let rewritten = text.replace("/usr/lib/mangohud", &lib_replacement);
            fs::write(&path, rewritten).map_err(|e| e.to_string())?;
        }
    }

    let bin_path = staging.join("usr/bin/mangohud");
    if let Ok(text) = fs::read_to_string(&bin_path) {
        let rewritten = text.replace("/usr/lib/mangohud", &lib_replacement);
        fs::write(&bin_path, rewritten).map_err(|e| e.to_string())?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if bin_path.is_file() {
            let _ = fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755));
        }
    }

    if root.exists() {
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    }
    ensure_managed_lib_layout(&staging);
    fs::rename(&staging, &root).map_err(|e| e.to_string())?;

    if let Some(home) = crate::platform::home() {
        let user_layers = home.join(".local/share/vulkan/implicit_layer.d");
        if fs::create_dir_all(&user_layers).is_ok() {
            for manifest in ["MangoHud.x86_64.json", "MangoHud.x86.json"] {
                let src = root.join("usr/share/vulkan/implicit_layer.d").join(manifest);
                if src.is_file() {
                    let _ = fs::copy(&src, user_layers.join(manifest));
                }
            }
        }
    }

    install_flatpak_vulkan_layer_best_effort();

    managed_binary(data_dir)
        .ok_or_else(|| "MangoHud extracted, but mangohud executable was not found".into())
}

#[cfg(not(target_os = "linux"))]
pub fn install_managed(_data_dir: &Path) -> Result<PathBuf, String> {
    Err("MangoHud is only supported on Linux".into())
}

#[cfg(target_os = "linux")]
fn install_flatpak_vulkan_layer_best_effort() {
    use std::process::{Command, Stdio};
    let in_flatpak = Path::new("/.flatpak-info").is_file();
    if !in_flatpak && crate::discovery::program("flatpak").is_none() {
        return;
    }
    for branch in ["26.08", "25.08", "24.08"] {
        let mut cmd = if in_flatpak {
            let mut c = Command::new("flatpak-spawn");
            c.args(["--host", "flatpak"]);
            c
        } else {
            Command::new("flatpak")
        };
        let _ = cmd
            .args([
                "install",
                "--user",
                "-y",
                "--noninteractive",
                "flathub",
                &format!("org.freedesktop.Platform.VulkanLayer.MangoHud//{branch}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn uninstall_managed(data_dir: &Path) -> Result<(), String> {
    let root = managed_root(data_dir);
    let root_marker = root.to_string_lossy().into_owned();
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    if let Some(home) = crate::platform::home() {
        let user_layers = home.join(".local/share/vulkan/implicit_layer.d");
        for manifest in ["MangoHud.x86_64.json", "MangoHud.x86.json"] {
            let path = user_layers.join(manifest);
            if let Ok(text) = std::fs::read_to_string(&path)
                && text.contains(&root_marker)
            {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    Ok(())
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

    #[test]
    fn managed_mangohud_detection_and_uninstall_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let root = managed_root(dir.path());
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::create_dir_all(root.join("usr/share/vulkan/implicit_layer.d")).unwrap();
        std::fs::write(root.join("usr/bin/mangohud"), "#!/bin/sh\n").unwrap();
        std::fs::write(
            root.join("usr/share/vulkan/implicit_layer.d/MangoHud.x86_64.json"),
            "{}",
        )
        .unwrap();

        assert_eq!(detect_state(dir.path()), MangoHudInstallState::Managed);
        assert!(managed_binary(dir.path()).is_some());
        assert!(managed_layer_dir(dir.path()).is_some());

        uninstall_managed(dir.path()).unwrap();
        assert!(managed_binary(dir.path()).is_none());
        assert!(managed_layer_dir(dir.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn managed_mangohud_heals_multiarch_lib_symlinks_for_ld_preload_dollar_lib() {
        let dir = tempfile::tempdir().unwrap();
        let root = managed_root(dir.path());
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::create_dir_all(root.join("usr/lib/mangohud/lib64")).unwrap();
        std::fs::create_dir_all(root.join("usr/lib/mangohud/lib32")).unwrap();
        std::fs::write(root.join("usr/bin/mangohud"), "#!/bin/sh\n").unwrap();
        std::fs::write(
            root.join("usr/lib/mangohud/lib64/libMangoHud_shim.so"),
            "64",
        )
        .unwrap();
        std::fs::write(
            root.join("usr/lib/mangohud/lib32/libMangoHud_shim.so"),
            "32",
        )
        .unwrap();

        assert!(managed_binary(dir.path()).is_some());

        let lib_root = root.join("usr/lib/mangohud");
        assert_eq!(
            std::fs::read_to_string(lib_root.join("lib/x86_64-linux-gnu/libMangoHud_shim.so"))
                .unwrap(),
            "64"
        );
        assert_eq!(
            std::fs::read_to_string(lib_root.join("lib/i386-linux-gnu/libMangoHud_shim.so"))
                .unwrap(),
            "32"
        );
        assert_eq!(
            std::fs::read_to_string(lib_root.join("lib/libMangoHud_shim.so")).unwrap(),
            "32"
        );
    }
}
