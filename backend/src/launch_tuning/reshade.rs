use crate::diagnostics::{
    anticheat::{self, AntiCheatMatch},
    pe::{self, PeArch},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderApi {
    Dxgi,
    D3d9,
    OpenGl,
    Vulkan,
    DDraw,
    D3d8,
}

impl RenderApi {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dxgi => "DirectX 10/11/12 (DXGI)",
            Self::D3d9 => "DirectX 9",
            Self::OpenGl => "OpenGL",
            Self::Vulkan => "Vulkan",
            Self::DDraw => "DirectDraw",
            Self::D3d8 => "DirectX 8",
        }
    }

    pub fn proxy_dll(self) -> Option<&'static str> {
        match self {
            Self::Dxgi => Some("dxgi"),
            Self::D3d9 => Some("d3d9"),
            Self::OpenGl => Some("opengl32"),
            Self::DDraw => Some("ddraw"),
            Self::Vulkan | Self::D3d8 => None,
        }
    }

    pub fn from_imports(imports: &[String]) -> Option<Self> {
        let has = |pred: fn(&str) -> bool| imports.iter().any(|dll| pred(dll));
        if has(|d| d.starts_with("vulkan-1")) {
            Some(Self::Vulkan)
        } else if has(|d| d.starts_with("dxgi") || d.starts_with("d3d1") || d.contains("gfsdk")) {
            Some(Self::Dxgi)
        } else if has(|d| d.starts_with("d3d9")) {
            Some(Self::D3d9)
        } else if has(|d| d.starts_with("d3d8")) {
            Some(Self::D3d8)
        } else if has(|d| d.starts_with("ddraw")) {
            Some(Self::DDraw)
        } else if has(|d| d.starts_with("opengl32")) {
            Some(Self::OpenGl)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReShadeConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_override: Option<RenderApi>,
    #[serde(default)]
    pub allow_with_anticheat: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReShadeInspection {
    pub exe: Option<PathBuf>,
    pub arch: Option<PeArch>,
    pub detected_api: Option<RenderApi>,
    pub anticheat: Option<AntiCheatMatch>,
    pub blocked_by_anticheat: bool,
    pub warning: Option<String>,
}

pub fn inspect_game(
    exe: Option<&Path>,
    install_dir: Option<&Path>,
    store: &str,
    game_id: &str,
    title: &str,
    anticheat_db: &[anticheat::AntiCheatEntry],
    cfg: &ReShadeConfig,
) -> ReShadeInspection {
    let (arch, detected_api) = exe
        .and_then(|path| pe::info(path).ok())
        .map(|info| {
            (
                PeArch::from_machine(info.machine),
                RenderApi::from_imports(&info.imports),
            )
        })
        .unwrap_or((None, None));

    let anticheat = anticheat::lookup(anticheat_db, store, game_id, title, install_dir);
    let blocked_by_anticheat = anticheat.is_some() && !cfg.allow_with_anticheat;
    let warning = if let Some(ac) = &anticheat {
        let names = if ac.names.is_empty() {
            "anti-cheat".to_owned()
        } else {
            ac.names.join(", ")
        };
        Some(format!(
            "Anti-cheat detected ({names}): DLL injection may trigger bans or launch failures."
        ))
    } else if matches!(detected_api, Some(RenderApi::Vulkan | RenderApi::D3d8)) {
        Some(format!(
            "Detected {} — DLL proxy ReShade is not supported for this API.",
            detected_api.unwrap().label()
        ))
    } else {
        None
    };

    ReShadeInspection {
        exe: exe.map(Path::to_path_buf),
        arch,
        detected_api,
        anticheat,
        blocked_by_anticheat,
        warning,
    }
}

pub fn dll_override_for_launch(
    cfg: &ReShadeConfig,
    inspection: &ReShadeInspection,
) -> Result<Option<String>, String> {
    if !cfg.enabled {
        return Ok(None);
    }
    if inspection.blocked_by_anticheat {
        return Err(inspection
            .warning
            .clone()
            .unwrap_or_else(|| "ReShade is blocked by anti-cheat guard".into()));
    }
    let api = cfg
        .api_override
        .or(inspection.detected_api)
        .unwrap_or(RenderApi::Dxgi);
    let Some(proxy) = api.proxy_dll() else {
        return Err(format!(
            "ReShade DLL proxy is not supported for {}",
            api.label()
        ));
    };
    let mut parts = vec![format!("{proxy}=n,b")];
    if matches!(api, RenderApi::Dxgi | RenderApi::D3d9) {
        parts.push("d3dcompiler_47=n,b".into());
    }
    Ok(Some(parts.join(";")))
}

pub fn merge_winedlloverrides(existing: Option<&str>, addition: &str) -> String {
    match existing.map(str::trim).filter(|s| !s.is_empty()) {
        Some(prev) => format!("{prev};{addition}"),
        None => addition.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::pe::{MACHINE_X64, build_test_pe};

    #[test]
    fn detects_pe_render_api_and_guards_anticheat_games() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("game.exe");
        std::fs::write(&exe, build_test_pe(MACHINE_X64, &["d3d11.dll", "dxgi.dll"], &[])).unwrap();

        let ac_db = vec![anticheat::AntiCheatEntry {
            name: "Protected Shooter".into(),
            status: "Supported".into(),
            anticheats: vec!["Easy Anti-Cheat".into()],
            store_ids: anticheat::StoreIds {
                steam: Some("777".into()),
                epic: None,
            },
        }];

        let cfg = ReShadeConfig {
            enabled: true,
            api_override: None,
            allow_with_anticheat: false,
        };
        let inspected = inspect_game(
            Some(&exe),
            Some(dir.path()),
            "steam",
            "777",
            "Protected Shooter",
            &ac_db,
            &cfg,
        );
        assert_eq!(inspected.arch, Some(PeArch::X64));
        assert_eq!(inspected.detected_api, Some(RenderApi::Dxgi));
        assert!(inspected.blocked_by_anticheat);
        assert!(dll_override_for_launch(&cfg, &inspected).is_err());

        let allowed = ReShadeConfig {
            allow_with_anticheat: true,
            ..cfg
        };
        let inspected_allowed = inspect_game(
            Some(&exe),
            Some(dir.path()),
            "steam",
            "777",
            "Protected Shooter",
            &ac_db,
            &allowed,
        );
        assert!(!inspected_allowed.blocked_by_anticheat);
        assert_eq!(
            dll_override_for_launch(&allowed, &inspected_allowed).unwrap().as_deref(),
            Some("dxgi=n,b;d3dcompiler_47=n,b")
        );
    }
}
