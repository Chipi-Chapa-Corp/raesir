use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunnerKind {
    Proton,
    Wine,
}

impl RunnerKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Proton => "Proton",
            Self::Wine => "Wine",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerOrigin {
    Managed,
    Steam,
    Heroic,
    Lutris,
    System,
    Custom,
}

impl RunnerOrigin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Managed => "Raesir",
            Self::Steam => "Steam",
            Self::Heroic => "Heroic",
            Self::Lutris => "Lutris",
            Self::System => "System",
            Self::Custom => "Custom",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledBuild {
    pub name: String,
    pub kind: RunnerKind,
    pub origin: RunnerOrigin,
    pub root: PathBuf,
    pub bin: PathBuf,
    pub is_latest_channel: bool,
    pub upstream_tag: Option<String>,
}

impl InstalledBuild {
    pub fn id(&self) -> String {
        self.bin.to_string_lossy().into_owned()
    }

    pub fn proton_dir(&self) -> Option<&Path> {
        (self.kind == RunnerKind::Proton).then_some(self.root.as_path())
    }

    pub fn supports_wayland(&self) -> bool {
        self.kind == RunnerKind::Proton
            && [
                "files/lib/wine/x86_64-windows/winewayland.drv",
                "dist/lib/wine/x86_64-windows/winewayland.drv",
            ]
            .iter()
            .any(|rel| self.root.join(rel).is_file())
    }
}

pub fn managed_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("proton")
}

pub fn detect_in_dir(dir: &Path, origin: RunnerOrigin) -> Vec<InstalledBuild> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.filter_map(Result::ok) {
        let root = entry.path();
        if !root.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(build) = inspect_build_dir(&root, &name, origin) {
            found.push(build);
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

pub fn inspect_build_dir(root: &Path, fallback_name: &str, origin: RunnerOrigin) -> Option<InstalledBuild> {
    let proton_script = root.join("proton");
    if proton_script.is_file() {
        let name = compatibility_display_name(root).unwrap_or_else(|| fallback_name.to_owned());
        let is_latest_channel = fallback_name.ends_with("-latest") || name.ends_with("-latest");
        return Some(InstalledBuild {
            name,
            kind: RunnerKind::Proton,
            origin,
            root: root.to_path_buf(),
            bin: proton_script,
            is_latest_channel,
            upstream_tag: None,
        });
    }
    for rel in ["bin/wine", "bin/wine64", "files/bin/wine"] {
        let wine_bin = root.join(rel);
        if wine_bin.is_file() {
            return Some(InstalledBuild {
                name: fallback_name.to_owned(),
                kind: RunnerKind::Wine,
                origin,
                root: root.to_path_buf(),
                bin: wine_bin,
                is_latest_channel: fallback_name.ends_with("-latest"),
                upstream_tag: None,
            });
        }
    }
    None
}

fn compatibility_display_name(root: &Path) -> Option<String> {
    let vdf = std::fs::read_to_string(root.join("compatibilitytool.vdf")).ok()?;
    for line in vdf.lines() {
        let trimmed = line.trim();
        if trimmed.to_ascii_lowercase().starts_with("\"display_name\"") {
            let parts: Vec<&str> = trimmed.split('"').collect();
            if parts.len() >= 4 {
                let value = parts[3].trim();
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    None
}

pub fn detect_all(
    data_dir: &Path,
    custom_paths: &[String],
    include_system: bool,
) -> Vec<InstalledBuild> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |build: InstalledBuild| {
        let canonical = build
            .bin
            .canonicalize()
            .unwrap_or_else(|_| build.bin.clone());
        if seen.insert(canonical) {
            out.push(build);
        }
    };

    for build in detect_in_dir(&managed_dir(data_dir), RunnerOrigin::Managed) {
        push(build);
    }

    if include_system && let Some(home) = crate::platform::home() {
        let steam_compat = [
            home.join(".local/share/Steam/compatibilitytools.d"),
            home.join(".steam/root/compatibilitytools.d"),
            home.join(".steam/steam/compatibilitytools.d"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam/compatibilitytools.d"),
        ];
        for dir in steam_compat {
            for build in detect_in_dir(&dir, RunnerOrigin::Steam) {
                push(build);
            }
        }

        let steam_common = [
            home.join(".local/share/Steam/steamapps/common"),
            home.join(".steam/steam/steamapps/common"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common"),
        ];
        for dir in steam_common {
            for build in detect_in_dir(&dir, RunnerOrigin::Steam) {
                if build.kind == RunnerKind::Proton {
                    push(build);
                }
            }
        }

        for dir in [
            home.join(".config/heroic/tools/proton"),
            home.join(".config/heroic/tools/wine"),
            home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/tools/proton"),
            home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/tools/wine"),
        ] {
            for build in detect_in_dir(&dir, RunnerOrigin::Heroic) {
                push(build);
            }
        }

        for build in detect_in_dir(&home.join(".local/share/lutris/runners/wine"), RunnerOrigin::Lutris)
        {
            push(build);
        }
    }

    for custom in custom_paths {
        let path = PathBuf::from(custom.trim());
        if path.is_dir() {
            let fallback = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| custom.clone());
            if let Some(build) = inspect_build_dir(&path, &fallback, RunnerOrigin::Custom) {
                push(build);
            }
        } else if path.is_file() {
            let name = path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| custom.clone());
            let kind = if path.file_name().is_some_and(|n| n == "proton") {
                RunnerKind::Proton
            } else {
                RunnerKind::Wine
            };
            push(InstalledBuild {
                name,
                kind,
                origin: RunnerOrigin::Custom,
                root: path.parent().unwrap_or(Path::new("/")).to_path_buf(),
                bin: path,
                is_latest_channel: false,
                upstream_tag: None,
            });
        }
    }

    if include_system && let Some(wine) = crate::discovery::program("wine") {
        let bin = PathBuf::from(wine);
        let root = bin
            .parent()
            .and_then(Path::parent)
            .unwrap_or(Path::new("/usr"))
            .to_path_buf();
        push(InstalledBuild {
            name: "System Wine".into(),
            kind: RunnerKind::Wine,
            origin: RunnerOrigin::System,
            root,
            bin,
            is_latest_channel: false,
            upstream_tag: None,
        });
    }

    out.sort_by(|a, b| {
        let rank = |b: &InstalledBuild| -> (u8, u8, u8, String) {
            let kind_rank = if b.kind == RunnerKind::Proton { 0 } else { 1 };
            let origin_rank = match b.origin {
                RunnerOrigin::Managed => 0,
                RunnerOrigin::Steam => 1,
                RunnerOrigin::Heroic => 2,
                RunnerOrigin::Lutris => 3,
                RunnerOrigin::Custom => 4,
                RunnerOrigin::System => 5,
            };
            let latest_rank = if b.is_latest_channel { 0 } else { 1 };
            (kind_rank, origin_rank, latest_rank, b.name.to_lowercase())
        };
        rank(a).cmp(&rank(b))
    });

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_managed_proton_and_custom_wine_builds_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let managed = managed_dir(dir.path()).join("GE-Proton-latest");
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::write(managed.join("proton"), "#!/bin/sh\n").unwrap();
        std::fs::write(
            managed.join("compatibilitytool.vdf"),
            "\"compatibilitytools\" { \"compat_tools\" { \"GE-Proton\" { \"display_name\" \"GE-Proton-latest\" } } }",
        )
        .unwrap();

        let wine_dir = dir.path().join("custom-wine");
        std::fs::create_dir_all(wine_dir.join("bin")).unwrap();
        std::fs::write(wine_dir.join("bin/wine"), "bin").unwrap();

        let builds = detect_all(
            dir.path(),
            &[
                wine_dir.to_string_lossy().into_owned(),
                managed.to_string_lossy().into_owned(),
            ],
            false,
        );
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].name, "GE-Proton-latest");
        assert_eq!(builds[0].kind, RunnerKind::Proton);
        assert_eq!(builds[0].origin, RunnerOrigin::Managed);
        assert!(builds[0].is_latest_channel);
        assert_eq!(builds[1].name, "custom-wine");
        assert_eq!(builds[1].kind, RunnerKind::Wine);
        assert_eq!(builds[1].origin, RunnerOrigin::Custom);
    }
}
