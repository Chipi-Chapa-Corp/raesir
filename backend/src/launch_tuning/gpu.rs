use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

pub const PCI_NVIDIA: u16 = 0x10de;
pub const PCI_AMD: u16 = 0x1002;
pub const PCI_INTEL: u16 = 0x8086;
pub const SHADER_CACHE_BYTES: &str = "10737418240";
pub const WINDOWS_GPU_PREF_KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DlssPreset {
    #[default]
    Game,
    Latest,
    K,
    E,
}

impl DlssPreset {
    pub const ALL: [Self; 4] = [Self::Game, Self::Latest, Self::K, Self::E];

    pub fn label(self) -> &'static str {
        match self {
            Self::Game => "Game default",
            Self::Latest => "Latest",
            Self::K => "Preset K (DLSS 4)",
            Self::E => "Preset E (CNN)",
        }
    }

    pub fn drs_value(self) -> Option<&'static str> {
        match self {
            Self::Game => None,
            Self::Latest => Some("render_preset_latest"),
            Self::K => Some("render_preset_k"),
            Self::E => Some("render_preset_e"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowsGpuPreference {
    #[default]
    System,
    PowerSaving,
    HighPerformance,
}

impl WindowsGpuPreference {
    pub const ALL: [Self; 3] = [Self::System, Self::PowerSaving, Self::HighPerformance];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System default",
            Self::PowerSaving => "Power saving",
            Self::HighPerformance => "High performance",
        }
    }

    pub fn registry_value(self) -> Option<u32> {
        match self {
            Self::System => None,
            Self::PowerSaving => Some(1),
            Self::HighPerformance => Some(2),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl GpuVendor {
    pub fn from_pci(vendor_id: u16) -> Self {
        match vendor_id {
            PCI_NVIDIA => Self::Nvidia,
            PCI_AMD => Self::Amd,
            PCI_INTEL => Self::Intel,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Other => "GPU",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedGpu {
    pub pci_slot: String,
    pub vendor_id: u16,
    pub device_id: u16,
    pub vendor: GpuVendor,
    pub name: String,
    pub primary: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuTuning {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default)]
    pub smooth_motion: bool,
    #[serde(default)]
    pub reflex: bool,
    #[serde(default)]
    pub dlss_upgrade: bool,
    #[serde(default)]
    pub dlss_preset: DlssPreset,
    #[serde(default)]
    pub fsr4_upgrade: bool,
    #[serde(default)]
    pub xess_upgrade: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_lag: Option<bool>,
    #[serde(default)]
    pub shader_cache: bool,
    #[serde(default)]
    pub windows_preference: WindowsGpuPreference,
}

pub fn detect_gpus() -> Vec<DetectedGpu> {
    #[cfg(target_os = "linux")]
    {
        detect_linux_gpus_in(Path::new("/sys/class/drm"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

pub fn detect_linux_gpus_in(drm_root: &Path) -> Vec<DetectedGpu> {
    let mut cards = Vec::new();
    let Ok(entries) = std::fs::read_dir(drm_root) else {
        return cards;
    };
    for entry in entries.filter_map(Result::ok) {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if !fname.starts_with("card") || fname.contains('-') {
            continue;
        }
        let dev = entry.path().join("device");
        let Some(vendor_id) = read_hex_u16(&dev.join("vendor")) else {
            continue;
        };
        let Some(device_id) = read_hex_u16(&dev.join("device")) else {
            continue;
        };
        let pci_slot = dev
            .canonicalize()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| fname.clone());
        let primary = std::fs::read_to_string(dev.join("boot_vga"))
            .ok()
            .is_some_and(|s| s.trim() == "1");
        let vendor = GpuVendor::from_pci(vendor_id);
        let name = format!("{} GPU ({pci_slot})", vendor.label());
        if !cards.iter().any(|c: &DetectedGpu| c.pci_slot == pci_slot) {
            cards.push(DetectedGpu {
                pci_slot,
                vendor_id,
                device_id,
                vendor,
                name,
                primary,
            });
        }
    }
    cards.sort_by(|a, b| b.primary.cmp(&a.primary).then_with(|| a.pci_slot.cmp(&b.pci_slot)));
    cards
}

fn read_hex_u16(path: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim().trim_start_matches("0x").trim_start_matches("0X");
    u16::from_str_radix(trimmed, 16).ok()
}

pub fn dri_prime_tag(pci_slot: &str) -> String {
    format!("pci-{}", pci_slot.replace([':', '.'], "_"))
}

pub fn detect_mesa_anti_lag() -> bool {
    #[cfg(target_os = "linux")]
    {
        for path in [
            "/usr/share/vulkan/implicit_layer.d/VkLayer_MESA_anti_lag.json",
            "/usr/lib/x86_64-linux-gnu/GL/default/share/vulkan/implicit_layer.d/VkLayer_MESA_anti_lag.json",
            "/usr/lib/x86_64-linux-gnu/GL/default/vulkan/implicit_layer.d/VkLayer_MESA_anti_lag.json",
            "/run/host/usr/share/vulkan/implicit_layer.d/VkLayer_MESA_anti_lag.json",
            "/etc/vulkan/implicit_layer.d/VkLayer_MESA_anti_lag.json",
        ] {
            if Path::new(path).is_file() {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn linux_env(
    tuning: &GpuTuning,
    gpus: &[DetectedGpu],
    is_proton: bool,
    global_anti_lag: bool,
    mesa_anti_lag_available: bool,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let selected = tuning
        .device
        .as_deref()
        .and_then(|slot| gpus.iter().find(|g| g.pci_slot == slot));

    if let Some(card) = selected {
        env.insert("DRI_PRIME".into(), dri_prime_tag(&card.pci_slot));
        env.insert(
            "MESA_VK_DEVICE_SELECT".into(),
            format!("{:04x}:{:04x}", card.vendor_id, card.device_id),
        );
        if card.vendor == GpuVendor::Nvidia {
            if !card.primary {
                env.insert("__NV_PRIME_RENDER_OFFLOAD".into(), "1".into());
                env.insert("__VK_LAYER_NV_optimus".into(), "NVIDIA_only".into());
                env.insert("__GLX_VENDOR_LIBRARY_NAME".into(), "nvidia".into());
            }
        } else {
            env.insert("__GLX_VENDOR_LIBRARY_NAME".into(), "mesa".into());
        }
    }

    let vendor = selected
        .map(|c| c.vendor)
        .or_else(|| gpus.iter().find(|c| c.primary).map(|c| c.vendor))
        .or_else(|| gpus.first().map(|c| c.vendor));

    let allow_nvidia = vendor.is_none() || vendor == Some(GpuVendor::Nvidia);
    let allow_amd = vendor.is_none() || vendor == Some(GpuVendor::Amd);
    let allow_mesa = vendor != Some(GpuVendor::Nvidia);

    if allow_nvidia {
        if tuning.smooth_motion {
            env.insert("NVPRESENT_ENABLE_SMOOTH_MOTION".into(), "1".into());
        }
        if tuning.shader_cache {
            env.insert("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP".into(), "1".into());
            env.insert(
                "__GL_SHADER_DISK_CACHE_SIZE".into(),
                SHADER_CACHE_BYTES.into(),
            );
        }
        if is_proton {
            if tuning.reflex {
                env.insert("DXVK_NVAPI_VKREFLEX".into(), "1".into());
            }
            if tuning.dlss_upgrade {
                env.insert("PROTON_DLSS_UPGRADE".into(), "1".into());
                if let Some(drs) = tuning.dlss_preset.drs_value() {
                    env.insert(
                        "DXVK_NVAPI_DRS_NGX_DLSS_SR_OVERRIDE_RENDER_PRESET_SELECTION".into(),
                        drs.into(),
                    );
                }
            }
        }
    }
    if allow_amd && is_proton && tuning.fsr4_upgrade {
        env.insert("PROTON_FSR4_UPGRADE".into(), "1".into());
    }
    if is_proton && tuning.xess_upgrade {
        env.insert("PROTON_XESS_UPGRADE".into(), "1".into());
    }
    let effective_anti_lag = match tuning.anti_lag {
        Some(explicit) => explicit,
        None => global_anti_lag && mesa_anti_lag_available,
    };
    if allow_mesa && effective_anti_lag {
        env.insert("ENABLE_LAYER_MESA_ANTI_LAG".into(), "1".into());
    }

    env
}

pub trait WindowsGpuRegistry {
    fn read(&self, exe: &str) -> io::Result<Option<String>>;
    fn write(&self, exe: &str, value: &str) -> io::Result<()>;
    fn delete(&self, exe: &str) -> io::Result<()>;
}

pub fn format_windows_preference_data(existing: Option<&str>, pref: WindowsGpuPreference) -> Option<String> {
    let mut fields: Vec<String> = existing
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .filter(|item| !item.to_ascii_lowercase().starts_with("gpupreference="))
        .map(str::to_owned)
        .collect();
    if let Some(value) = pref.registry_value() {
        fields.insert(0, format!("GpuPreference={value}"));
    }
    if fields.is_empty() {
        None
    } else {
        Some(format!("{};", fields.join(";")))
    }
}

pub fn apply_windows_preference(
    registry: &dyn WindowsGpuRegistry,
    exe: &str,
    pref: WindowsGpuPreference,
) -> io::Result<Option<String>> {
    let previous = registry.read(exe)?;
    match format_windows_preference_data(previous.as_deref(), pref) {
        Some(next) => registry.write(exe, &next)?,
        None => {
            if previous.is_some() {
                registry.delete(exe)?;
            }
        }
    }
    Ok(previous)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn builds_vendor_aware_linux_gpu_environment() {
        let gpus = vec![
            DetectedGpu {
                pci_slot: "0000:00:02.0".into(),
                vendor_id: PCI_INTEL,
                device_id: 0x9a49,
                vendor: GpuVendor::Intel,
                name: "Intel GPU".into(),
                primary: true,
            },
            DetectedGpu {
                pci_slot: "0000:01:00.0".into(),
                vendor_id: PCI_NVIDIA,
                device_id: 0x2684,
                vendor: GpuVendor::Nvidia,
                name: "NVIDIA GPU".into(),
                primary: false,
            },
        ];

        let tuning = GpuTuning {
            device: Some("0000:01:00.0".into()),
            smooth_motion: true,
            reflex: true,
            dlss_upgrade: true,
            dlss_preset: DlssPreset::K,
            fsr4_upgrade: true,
            xess_upgrade: true,
            anti_lag: Some(true),
            shader_cache: true,
            windows_preference: WindowsGpuPreference::System,
        };
        let env = linux_env(&tuning, &gpus, true, true, true);
        assert_eq!(env.get("DRI_PRIME").map(String::as_str), Some("pci-0000_01_00_0"));
        assert_eq!(env.get("MESA_VK_DEVICE_SELECT").map(String::as_str), Some("10de:2684"));
        assert_eq!(env.get("__NV_PRIME_RENDER_OFFLOAD").map(String::as_str), Some("1"));
        assert_eq!(env.get("NVPRESENT_ENABLE_SMOOTH_MOTION").map(String::as_str), Some("1"));
        assert_eq!(env.get("DXVK_NVAPI_VKREFLEX").map(String::as_str), Some("1"));
        assert_eq!(env.get("PROTON_DLSS_UPGRADE").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("DXVK_NVAPI_DRS_NGX_DLSS_SR_OVERRIDE_RENDER_PRESET_SELECTION")
                .map(String::as_str),
            Some("render_preset_k")
        );
        assert_eq!(env.get("PROTON_XESS_UPGRADE").map(String::as_str), Some("1"));
        // AMD/Mesa flags stay off on NVIDIA card
        assert!(!env.contains_key("PROTON_FSR4_UPGRADE"));
        assert!(!env.contains_key("ENABLE_LAYER_MESA_ANTI_LAG"));
    }

    #[test]
    fn windows_gpu_preference_preserves_other_registry_fields() {
        struct FakeRegistry(RefCell<BTreeMap<String, String>>);
        impl WindowsGpuRegistry for FakeRegistry {
            fn read(&self, exe: &str) -> io::Result<Option<String>> {
                Ok(self.0.borrow().get(exe).cloned())
            }
            fn write(&self, exe: &str, value: &str) -> io::Result<()> {
                self.0.borrow_mut().insert(exe.into(), value.into());
                Ok(())
            }
            fn delete(&self, exe: &str) -> io::Result<()> {
                self.0.borrow_mut().remove(exe);
                Ok(())
            }
        }

        let reg = FakeRegistry(RefCell::new(BTreeMap::from([(
            r"C:\Games\Game.exe".into(),
            "AutoHDREnable=1;".into(),
        )])));
        apply_windows_preference(&reg, r"C:\Games\Game.exe", WindowsGpuPreference::HighPerformance)
            .unwrap();
        assert_eq!(
            reg.read(r"C:\Games\Game.exe").unwrap().as_deref(),
            Some("GpuPreference=2;AutoHDREnable=1;")
        );
        apply_windows_preference(&reg, r"C:\Games\Game.exe", WindowsGpuPreference::System).unwrap();
        assert_eq!(
            reg.read(r"C:\Games\Game.exe").unwrap().as_deref(),
            Some("AutoHDREnable=1;")
        );
    }
}
