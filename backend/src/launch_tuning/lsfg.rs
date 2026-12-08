use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MULTIPLIERS: [u32; 4] = [2, 3, 4, 5];
pub const FLOW_SCALES: [u32; 5] = [50, 65, 75, 85, 100];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LsfgLayer {
    V1,
    V2,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LsfgConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_multiplier")]
    pub multiplier: u32,
    #[serde(default = "default_flow_scale")]
    pub flow_scale: u32,
    #[serde(default)]
    pub performance: bool,
    #[serde(default)]
    pub hdr: bool,
    #[serde(default)]
    pub profile: String,
}

fn default_multiplier() -> u32 {
    2
}

fn default_flow_scale() -> u32 {
    100
}

impl Default for LsfgConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            multiplier: 2,
            flow_scale: 100,
            performance: false,
            hdr: false,
            profile: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LsfgInstall {
    pub layer: Option<LsfgLayer>,
    pub dll_path: Option<PathBuf>,
    pub profiles: Vec<String>,
}

pub fn detect_install() -> LsfgInstall {
    if !cfg!(target_os = "linux") {
        return LsfgInstall::default();
    }
    let layer = detect_layer();
    let Some(layer) = layer else {
        return LsfgInstall::default();
    };
    let dll_name = match layer {
        LsfgLayer::V2 => "lsfg-vk.dll",
        LsfgLayer::V1 => "Lossless.dll",
    };
    let dll_path = find_lossless_scaling_dll(dll_name);
    let profiles = match layer {
        LsfgLayer::V2 => read_profiles(),
        LsfgLayer::V1 => Vec::new(),
    };
    LsfgInstall {
        layer: Some(layer),
        dll_path,
        profiles,
    }
}

fn detect_layer() -> Option<LsfgLayer> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/vulkan/implicit_layer.d"),
        PathBuf::from("/usr/local/share/vulkan/implicit_layer.d"),
        PathBuf::from("/etc/vulkan/implicit_layer.d"),
    ];
    if let Some(home) = crate::platform::home() {
        dirs.push(home.join(".local/share/vulkan/implicit_layer.d"));
    }
    let manifests = [
        ("VkLayer_LSFGVK_frame_generation.json", LsfgLayer::V2),
        ("VkLayer_LSFGVK_frame_generation.x86_64.json", LsfgLayer::V2),
        ("VkLayer_LS_frame_generation.json", LsfgLayer::V1),
    ];
    for (manifest, layer) in manifests {
        if dirs.iter().any(|dir| dir.join(manifest).is_file()) {
            return Some(layer);
        }
    }
    None
}

fn find_lossless_scaling_dll(dll_name: &str) -> Option<PathBuf> {
    let home = crate::platform::home()?;
    let candidates = [
        home.join(".local/share/Steam/steamapps/common/Lossless Scaling"),
        home.join(".steam/steam/steamapps/common/Lossless Scaling"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Lossless Scaling"),
    ];
    candidates
        .into_iter()
        .map(|dir| dir.join(dll_name))
        .find(|p| p.is_file())
}

fn read_profiles() -> Vec<String> {
    let path = std::env::var_os("LSFGVK_CONFIG")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(|p| PathBuf::from(p).join("lsfg-vk/conf.toml"))
        })
        .or_else(|| crate::platform::home().map(|h| h.join(".config/lsfg-vk/conf.toml")));
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| parse_profile_names(&text))
        .unwrap_or_default()
}

pub fn parse_profile_names(toml_text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_profile = false;
    for raw in toml_text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with("[[") && line.ends_with("]]") {
            in_profile = line.trim_matches(['[', ']', ' ']) == "profile";
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_profile = false;
            continue;
        }
        if in_profile
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            let name = value.trim().trim_matches('"').trim_matches('\'').trim();
            if !name.is_empty() && !names.iter().any(|existing: &String| existing == name) {
                names.push(name.to_owned());
            }
        }
    }
    names
}

pub fn env_for_layer(
    cfg: &LsfgConfig,
    layer: LsfgLayer,
    dll: Option<&Path>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if !cfg.enabled {
        return env;
    }
    let multiplier = cfg.multiplier.clamp(2, 8);
    let flow = format!("{:.2}", cfg.flow_scale.clamp(25, 100) as f32 / 100.0);
    let bit = |b: bool| if b { "1" } else { "0" }.to_owned();
    match layer {
        LsfgLayer::V2 => {
            if let Some(dll) = dll {
                env.insert("LSFGVK_DLL_PATH".into(), dll.to_string_lossy().into_owned());
            }
            if !cfg.profile.trim().is_empty() {
                env.insert("LSFGVK_PROFILE".into(), cfg.profile.trim().to_owned());
                return env;
            }
            env.insert("LSFGVK_ENV".into(), "1".into());
            env.insert("LSFGVK_MULTIPLIER".into(), multiplier.to_string());
            env.insert("LSFGVK_FLOW_SCALE".into(), flow);
            env.insert("LSFGVK_PERFORMANCE_MODE".into(), bit(cfg.performance));
            if cfg.hdr {
                env.insert("LSFGVK_COLOR_SPACE".into(), "hdr10".into());
                env.insert("LSFGVK_TRANSFER_FUNCTION".into(), "pq".into());
            }
        }
        LsfgLayer::V1 => {
            if let Some(dll) = dll {
                env.insert("LSFG_DLL_PATH".into(), dll.to_string_lossy().into_owned());
            }
            env.insert("LSFG_LEGACY".into(), "1".into());
            env.insert("LSFG_MULTIPLIER".into(), multiplier.to_string());
            env.insert("LSFG_FLOW_SCALE".into(), flow);
            env.insert("LSFG_PERFORMANCE_MODE".into(), bit(cfg.performance));
            env.insert("LSFG_HDR_MODE".into(), bit(cfg.hdr));
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_v2_and_v1_env_vars_and_parses_profiles() {
        let cfg = LsfgConfig {
            enabled: true,
            multiplier: 3,
            flow_scale: 75,
            performance: true,
            hdr: true,
            profile: String::new(),
        };
        let v2 = env_for_layer(&cfg, LsfgLayer::V2, Some(Path::new("/steam/lsfg-vk.dll")));
        assert_eq!(v2.get("LSFGVK_ENV").map(String::as_str), Some("1"));
        assert_eq!(v2.get("LSFGVK_MULTIPLIER").map(String::as_str), Some("3"));
        assert_eq!(v2.get("LSFGVK_FLOW_SCALE").map(String::as_str), Some("0.75"));
        assert_eq!(v2.get("LSFGVK_PERFORMANCE_MODE").map(String::as_str), Some("1"));
        assert_eq!(v2.get("LSFGVK_COLOR_SPACE").map(String::as_str), Some("hdr10"));
        assert_eq!(
            v2.get("LSFGVK_DLL_PATH").map(String::as_str),
            Some("/steam/lsfg-vk.dll")
        );

        let v1 = env_for_layer(&cfg, LsfgLayer::V1, None);
        assert_eq!(v1.get("LSFG_LEGACY").map(String::as_str), Some("1"));
        assert_eq!(v1.get("LSFG_HDR_MODE").map(String::as_str), Some("1"));

        let profiles = parse_profile_names(
            r#"
            [global]
            dll = "/path/lsfg-vk.dll"

            [[profile]]
            name = "2x Quality"
            multiplier = 2

            [[profile]]
            name = "3x Smooth" # comment
            "#,
        );
        assert_eq!(profiles, vec!["2x Quality", "3x Smooth"]);
    }
}
