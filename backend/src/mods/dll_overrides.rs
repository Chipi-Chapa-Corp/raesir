//! Proxy DLL detection for automatic `WINEDLLOVERRIDES` injection and
//! script-extender launcher discovery across game folders and mod layers.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const PROXY_DLLS: &[&str] = &[
    "avrt",
    "bcrypt",
    "cryptbase",
    "d2d1",
    "d3d10",
    "d3d10_1",
    "d3d10core",
    "d3d11",
    "d3d12",
    "d3d8",
    "d3d9",
    "d3dcompiler_43",
    "d3dcompiler_47",
    "dbgcore",
    "dbghelp",
    "ddraw",
    "dinput",
    "dinput8",
    "dsound",
    "dwmapi",
    "dwrite",
    "dxgi",
    "hid",
    "iphlpapi",
    "msacm32",
    "msimg32",
    "mswsock",
    "netapi32",
    "opengl32",
    "powrprof",
    "profapi",
    "secur32",
    "shfolder",
    "userenv",
    "uxtheme",
    "version",
    "wer",
    "winhttp",
    "wininet",
    "winmm",
    "winspool",
    "wintrust",
    "ws2_32",
    "wsock32",
    "xinput1_1",
    "xinput1_2",
    "xinput1_3",
    "xinput1_4",
    "xinput9_1_0",
];

const EXE_SCAN_DEPTH: usize = 3;

pub fn is_proxy_dll(file_name: &str) -> bool {
    file_name
        .to_ascii_lowercase()
        .strip_suffix(".dll")
        .is_some_and(|stem| PROXY_DLLS.contains(&stem))
}

fn dir_entries(dir: &Path) -> Vec<(String, bool)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            let is_dir = entry.file_type().ok()?.is_dir();
            Some((name, is_dir))
        })
        .collect()
}

fn find_ci(dir: &Path, name: &str) -> Option<(String, bool)> {
    dir_entries(dir)
        .into_iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
}

fn resolve_ci(base: &Path, relative: &str) -> Option<PathBuf> {
    let mut current = base.to_path_buf();
    for part in relative.split('/').filter(|p| !p.is_empty()) {
        let (matched, _) = find_ci(&current, part)?;
        current.push(matched);
    }
    Some(current)
}

/// Relative `/`-separated directories under `game_dir` that contain an `.exe`.
pub fn exe_dirs(game_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(game_dir.to_path_buf(), String::new(), 0usize)];
    while let Some((dir, rel, depth)) = stack.pop() {
        let items = dir_entries(&dir);
        if items.iter().any(|(name, is_dir)| {
            !is_dir
                && Path::new(name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        }) {
            out.push(rel.clone());
        }
        if depth < EXE_SCAN_DEPTH {
            for (name, is_dir) in items {
                if is_dir {
                    let child = if rel.is_empty() {
                        name.clone()
                    } else {
                        format!("{rel}/{name}")
                    };
                    stack.push((dir.join(&name), child, depth + 1));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Detects proxy DLLs in `roots` at their top level and inside any folder in
/// `exe_dirs` (case-insensitively). Returns sorted, deduplicated lowercase stems.
pub fn detect_proxy_dlls(roots: &[&Path], exe_dirs: &[String]) -> Vec<String> {
    let mut search_dirs: Vec<&str> = vec![""];
    for dir in exe_dirs {
        if !dir.is_empty() && !search_dirs.contains(&dir.as_str()) {
            search_dirs.push(dir.as_str());
        }
    }
    let mut found = Vec::new();
    for root in roots {
        for rel in &search_dirs {
            let dir = if rel.is_empty() {
                root.to_path_buf()
            } else {
                let Some(resolved) = resolve_ci(root, rel).filter(|p| p.is_dir()) else {
                    continue;
                };
                resolved
            };
            for (name, is_dir) in dir_entries(&dir) {
                if is_dir {
                    continue;
                }
                if let Some(stem) = name.to_ascii_lowercase().strip_suffix(".dll")
                    && PROXY_DLLS.contains(&stem)
                {
                    found.push(stem.to_owned());
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Merges proxy DLL stems as `<dll>=n,b` into an existing `WINEDLLOVERRIDES`
/// string, preserving unrelated entries and replacing conflicting modes.
pub fn merge_winedlloverrides(existing: Option<&str>, add: &[String]) -> String {
    let ours: Vec<String> = add
        .iter()
        .map(|d| {
            let lower = d.trim().to_ascii_lowercase();
            lower.strip_suffix(".dll").unwrap_or(&lower).to_owned()
        })
        .filter(|d| !d.is_empty())
        .collect();
    let mut parts = Vec::new();
    for entry in existing
        .unwrap_or_default()
        .split(';')
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        let Some((modules, mode)) = entry.split_once('=') else {
            parts.push(entry.to_owned());
            continue;
        };
        let kept: Vec<&str> = modules
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty() && !ours.contains(&m.to_ascii_lowercase()))
            .collect();
        if !kept.is_empty() {
            parts.push(format!("{}={mode}", kept.join(",")));
        }
    }
    let mut emitted = Vec::new();
    for dll in &ours {
        if !emitted.contains(dll) {
            parts.push(format!("{dll}=n,b"));
            emitted.push(dll.clone());
        }
    }
    parts.join(";")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptExtenderSpec {
    pub name: &'static str,
    pub file: &'static str,
    pub swap_targets: &'static [&'static str],
}

pub const SCRIPT_EXTENDERS: &[ScriptExtenderSpec] = &[
    ScriptExtenderSpec {
        name: "SKSE",
        file: "skse64_loader.exe",
        swap_targets: &["skyrimse.exe", "skyrimselauncher.exe"],
    },
    ScriptExtenderSpec {
        name: "SKSE",
        file: "skse_loader.exe",
        swap_targets: &["tesv.exe", "skyrimlauncher.exe"],
    },
    ScriptExtenderSpec {
        name: "F4SE",
        file: "f4se_loader.exe",
        swap_targets: &["fallout4.exe", "fallout4launcher.exe"],
    },
    ScriptExtenderSpec {
        name: "SFSE",
        file: "sfse_loader.exe",
        swap_targets: &["starfield.exe"],
    },
    ScriptExtenderSpec {
        name: "NVSE",
        file: "nvse_loader.exe",
        swap_targets: &["falloutnv.exe", "falloutnvlauncher.exe"],
    },
    ScriptExtenderSpec {
        name: "OBSE",
        file: "obse_loader.exe",
        swap_targets: &["oblivion.exe", "oblivionlauncher.exe"],
    },
    ScriptExtenderSpec {
        name: "OBSE64",
        file: "obse64_loader.exe",
        swap_targets: &["oblivionremastered.exe"],
    },
    ScriptExtenderSpec {
        name: "BLSE",
        file: "Bannerlord.BLSE.Standalone.exe",
        swap_targets: &[
            "bannerlord.exe",
            "taleworlds.mountandblade.launcher.exe",
            "taleworlds.mountandblade.launcher.singleplayer.exe",
        ],
    },
    ScriptExtenderSpec {
        name: "ModEngine 2",
        file: "modengine2_launcher.exe",
        swap_targets: &["eldenring.exe", "darksoulsiii.exe"],
    },
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedExtender {
    pub name: String,
    pub relative_path: String,
    pub mod_id: Option<String>,
    pub swap_targets: Vec<String>,
}

/// Detects script extenders present in `game_dir` or in enabled mod `layers`
/// (ordered lowest priority first; later layers win).
pub fn detect_script_extenders(
    game_dir: &Path,
    layers: &[(String, PathBuf)],
) -> Vec<DetectedExtender> {
    let mut places = vec![String::new()];
    for dir in exe_dirs(game_dir) {
        if !dir.is_empty() && !places.contains(&dir) {
            places.push(dir);
        }
    }
    let mut found: Vec<DetectedExtender> = Vec::new();
    let mut scan_root = |root: &Path, mod_id: Option<&str>| {
        for spec in SCRIPT_EXTENDERS {
            for place in &places {
                let rel = if place.is_empty() {
                    spec.file.to_owned()
                } else {
                    format!("{place}/{}", spec.file)
                };
                let Some(path) = resolve_ci(root, &rel).filter(|p| p.is_file()) else {
                    continue;
                };
                let spelled = path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or(rel);
                found.retain(|item| !item.relative_path.eq_ignore_ascii_case(&spelled));
                found.push(DetectedExtender {
                    name: spec.name.to_owned(),
                    relative_path: spelled,
                    mod_id: mod_id.map(str::to_owned),
                    swap_targets: spec.swap_targets.iter().map(|s| (*s).to_owned()).collect(),
                });
                break;
            }
        }
    };
    scan_root(game_dir, None);
    for (id, layer_dir) in layers {
        scan_root(layer_dir, Some(id));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: PathBuf) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"MZ").unwrap();
    }

    #[test]
    fn detects_proxy_dlls_across_game_and_mod_layers_next_to_executables() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        put(game.join("Game.exe"));
        put(game.join("bin/x64/Cyberpunk2077.exe"));
        put(game.join("Data/other.txt"));

        let dirs = exe_dirs(&game);
        assert_eq!(dirs, ["", "bin/x64"]);

        let layer_a = dir.path().join("layer-a");
        let layer_b = dir.path().join("layer-b");
        put(layer_a.join("WinHTTP.DLL"));
        put(layer_a.join("Data/dxgi.dll"));
        put(layer_b.join("BIN/X64/version.dll"));
        put(layer_b.join("dinput8.dll"));
        put(layer_b.join("custom_mod.dll"));

        let detected = detect_proxy_dlls(&[&game, &layer_a, &layer_b], &dirs);
        assert_eq!(detected, ["dinput8", "version", "winhttp"]);
        assert!(is_proxy_dll("WINHTTP.dll"));
        assert!(!is_proxy_dll("custom_mod.dll"));
    }

    #[test]
    fn merges_winedlloverrides_preserving_unrelated_entries() {
        let add = vec!["winhttp".into(), "version.dll".into()];
        assert_eq!(
            merge_winedlloverrides(None, &add),
            "winhttp=n,b;version=n,b"
        );
        assert_eq!(
            merge_winedlloverrides(Some("mscoree=d;winhttp=b"), &add),
            "mscoree=d;winhttp=n,b;version=n,b"
        );
        assert_eq!(
            merge_winedlloverrides(Some("winhttp,Version,mshtml=n"), &add),
            "mshtml=n;winhttp=n,b;version=n,b"
        );
        assert_eq!(
            merge_winedlloverrides(Some("dinput8=n;"), &[String::from("DINPUT8")]),
            "dinput8=n,b"
        );
    }

    #[test]
    fn detects_script_extenders_in_game_and_mod_layers_with_last_layer_winning() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("Skyrim");
        put(game.join("SkyrimSE.exe"));
        put(game.join("Game/eldenring.exe"));

        let layer_a = dir.path().join("skse-old");
        let layer_b = dir.path().join("skse-new");
        let layer_c = dir.path().join("me2");
        put(layer_a.join("skse64_loader.exe"));
        put(layer_b.join("SKSE64_Loader.exe"));
        put(layer_c.join("Game/modengine2_launcher.exe"));

        let detected = detect_script_extenders(
            &game,
            &[
                ("a".into(), layer_a),
                ("b".into(), layer_b),
                ("c".into(), layer_c),
            ],
        );
        assert_eq!(detected.len(), 2);
        assert_eq!(detected[0].name, "SKSE");
        assert_eq!(detected[0].mod_id.as_deref(), Some("b"));
        assert_eq!(detected[0].relative_path, "SKSE64_Loader.exe");
        assert_eq!(detected[1].name, "ModEngine 2");
        assert_eq!(detected[1].mod_id.as_deref(), Some("c"));
    }
}
