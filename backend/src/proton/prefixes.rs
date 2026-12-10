use super::detect::{InstalledBuild, RunnerKind};
use crate::model::ActionTarget;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinePrefixInfo {
    pub path: PathBuf,
    pub name: String,
    pub exists: bool,
    pub has_winetricks_log: bool,
}

pub fn prefixes_root(data_dir: &Path) -> PathBuf {
    data_dir.join("prefixes")
}

pub fn sanitize_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "default".into()
    } else {
        out
    }
}

pub fn default_prefix_for_game(data_dir: &Path, game_key: &str) -> PathBuf {
    prefixes_root(data_dir).join(sanitize_key(game_key))
}

pub fn list_managed_prefixes(data_dir: &Path) -> Vec<WinePrefixInfo> {
    let root = prefixes_root(data_dir);
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return out;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let has_winetricks_log = path.join("winetricks.log").is_file()
            || path.join("pfx/winetricks.log").is_file();
        out.push(WinePrefixInfo {
            path,
            name,
            exists: true,
            has_winetricks_log,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn effective_wineprefix(prefix: &Path, kind: RunnerKind) -> PathBuf {
    if kind == RunnerKind::Proton
        && prefix.file_name().is_none_or(|name| name != "pfx")
        && prefix.join("pfx").is_dir()
    {
        prefix.join("pfx")
    } else {
        prefix.to_path_buf()
    }
}

pub fn compat_data_dir(prefix: &Path) -> PathBuf {
    if prefix.file_name().is_some_and(|name| name == "pfx") {
        prefix.parent().unwrap_or(prefix).to_path_buf()
    } else {
        prefix.to_path_buf()
    }
}

pub fn wine_binary_for_build(build: &InstalledBuild) -> PathBuf {
    match build.kind {
        RunnerKind::Wine => build.bin.clone(),
        RunnerKind::Proton => {
            for rel in ["files/bin/wine", "dist/bin/wine", "files/bin/wine64"] {
                let candidate = build.root.join(rel);
                if candidate.is_file() {
                    return candidate;
                }
            }
            build.bin.clone()
        }
    }
}

pub fn wineserver_for_build(build: &InstalledBuild) -> Option<PathBuf> {
    let candidates = match build.kind {
        RunnerKind::Wine => vec![
            build.bin.with_file_name("wineserver"),
            build.root.join("bin/wineserver"),
        ],
        RunnerKind::Proton => vec![
            build.root.join("files/bin/wineserver"),
            build.root.join("dist/bin/wineserver"),
        ],
    };
    candidates.into_iter().find(|p| p.is_file())
}

pub fn build_winecfg_command(
    build: &InstalledBuild,
    prefix: &Path,
    umu_id: Option<&str>,
) -> ActionTarget {
    build_prefix_exe_command(build, prefix, Path::new("winecfg"), &[], umu_id)
}

pub fn build_prefix_exe_command(
    build: &InstalledBuild,
    prefix: &Path,
    exe: &Path,
    extra_args: &[String],
    umu_id: Option<&str>,
) -> ActionTarget {
    let mut env = BTreeMap::new();
    match build.kind {
        RunnerKind::Proton => {
            let compat = compat_data_dir(prefix);
            let pfx = effective_wineprefix(prefix, RunnerKind::Proton);
            env.insert("WINEPREFIX".into(), pfx.to_string_lossy().into_owned());
            env.insert(
                "STEAM_COMPAT_DATA_PATH".into(),
                compat.to_string_lossy().into_owned(),
            );
            env.insert(
                "PROTONPATH".into(),
                build.root.to_string_lossy().into_owned(),
            );
            if let Some(id) = umu_id.filter(|s| !s.is_empty()) {
                env.insert("GAMEID".into(), id.to_owned());
            } else {
                env.insert("GAMEID".into(), "umu-default".into());
            }
            if let Some(umu) = crate::discovery::program("umu-run") {
                let mut args = vec![exe.to_string_lossy().into_owned()];
                args.extend(extra_args.iter().cloned());
                ActionTarget::Command {
                    program: umu,
                    args,
                    env,
                    cwd: exe
                        .parent()
                        .filter(|p| p.is_dir())
                        .map(|p| p.to_string_lossy().into_owned()),
                }
            } else {
                let mut args = vec!["run".into(), exe.to_string_lossy().into_owned()];
                args.extend(extra_args.iter().cloned());
                let steam_root = crate::platform::home().and_then(|home| {
                    [
                        home.join(".local/share/Steam"),
                        home.join(".steam/steam"),
                        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
                    ]
                    .into_iter()
                    .find(|root| root.is_dir())
                });
                let client_install_path = steam_root.unwrap_or_else(|| compat.clone());
                env.insert(
                    "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
                    client_install_path.to_string_lossy().into_owned(),
                );
                ActionTarget::Command {
                    program: build.bin.to_string_lossy().into_owned(),
                    args,
                    env,
                    cwd: exe
                        .parent()
                        .filter(|p| p.is_dir())
                        .map(|p| p.to_string_lossy().into_owned()),
                }
            }
        }
        RunnerKind::Wine => {
            env.insert("WINEPREFIX".into(), prefix.to_string_lossy().into_owned());
            let mut args = vec![exe.to_string_lossy().into_owned()];
            args.extend(extra_args.iter().cloned());
            ActionTarget::Command {
                program: build.bin.to_string_lossy().into_owned(),
                args,
                env,
                cwd: exe
                    .parent()
                    .filter(|p| p.is_dir())
                    .map(|p| p.to_string_lossy().into_owned()),
            }
        }
    }
}

pub fn build_winetricks_command(
    build: &InstalledBuild,
    prefix: &Path,
    verbs: &[String],
    unattended: bool,
) -> Result<ActionTarget, String> {
    let winetricks = crate::discovery::program("winetricks")
        .ok_or("winetricks is not installed on this system")?;
    let pfx = effective_wineprefix(prefix, build.kind);
    let wine = wine_binary_for_build(build);
    let mut env = BTreeMap::new();
    env.insert("WINEPREFIX".into(), pfx.to_string_lossy().into_owned());
    if wine.file_name().is_some_and(|n| n != "proton") {
        env.insert("WINE".into(), wine.to_string_lossy().into_owned());
    }
    if let Some(server) = wineserver_for_build(build) {
        env.insert("WINESERVER".into(), server.to_string_lossy().into_owned());
    }
    let mut args = Vec::new();
    if unattended && !verbs.is_empty() {
        args.push("-q".into());
    }
    if verbs.is_empty() {
        args.push("--gui".into());
    } else {
        args.extend(verbs.iter().cloned());
    }
    Ok(ActionTarget::Command {
        program: winetricks,
        args,
        env,
        cwd: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proton::detect::RunnerOrigin;

    #[test]
    fn builds_prefix_commands_for_proton_and_wine() {
        let dir = tempfile::tempdir().unwrap();
        let proton_root = dir.path().join("GE-Proton10-4");
        std::fs::create_dir_all(proton_root.join("files/bin")).unwrap();
        std::fs::write(proton_root.join("proton"), "#!/bin/sh\n").unwrap();
        std::fs::write(proton_root.join("files/bin/wine"), "bin").unwrap();
        std::fs::write(proton_root.join("files/bin/wineserver"), "bin").unwrap();

        let build = InstalledBuild {
            name: "GE-Proton10-4".into(),
            kind: RunnerKind::Proton,
            origin: RunnerOrigin::Managed,
            root: proton_root.clone(),
            bin: proton_root.join("proton"),
            is_latest_channel: false,
            upstream_tag: None,
        };
        let prefix = default_prefix_for_game(dir.path(), "epic:abc/123");
        assert!(prefix.ends_with("prefixes/epic_abc_123"));

        let cmd = build_winecfg_command(&build, &prefix, Some("umu-999"));
        let ActionTarget::Command { env, .. } = cmd else {
            panic!("expected command");
        };
        assert_eq!(env.get("GAMEID").map(String::as_str), Some("umu-999"));
        assert_eq!(
            env.get("PROTONPATH").map(String::as_str),
            Some(proton_root.to_string_lossy().as_ref())
        );
        assert_eq!(
            wineserver_for_build(&build),
            Some(proton_root.join("files/bin/wineserver"))
        );
        if crate::discovery::program("umu-run").is_none() {
            assert!(
                env.get("STEAM_COMPAT_CLIENT_INSTALL_PATH")
                    .is_some_and(|p| !p.is_empty())
            );
        }
    }
}
