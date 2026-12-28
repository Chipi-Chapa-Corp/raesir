use super::catalog::{EmulatorDefinition, LaunchKind, definitions};
use crate::{discovery, platform};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedEmulator {
    pub definition_id: String,
    pub name: String,
    pub executable: String,
    pub launch_kind: LaunchKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flatpak_id: Option<String>,
    pub source: String,
}

pub trait DetectEnv {
    fn which(&self, name: &str) -> Option<String>;
    fn flatpak_installed(&self, id: &str) -> bool;
    fn is_file(&self, path: &Path) -> bool;
    fn read_dir_names(&self, dir: &Path) -> Vec<String>;
    fn home(&self) -> Option<PathBuf>;
    fn env_var(&self, key: &str) -> Option<String>;
}

#[derive(Default, Clone, Copy)]
pub struct SystemEnv;

impl DetectEnv for SystemEnv {
    fn which(&self, name: &str) -> Option<String> {
        let found = discovery::program(name)?;
        Some(scoop_shim_target(&found).unwrap_or(found))
    }

    fn flatpak_installed(&self, id: &str) -> bool {
        if cfg!(windows) {
            return false;
        }
        if Path::new("/var/lib/flatpak/app").join(id).join("current").exists() {
            return true;
        }
        if let Some(home) = self.home()
            && home
                .join(".local/share/flatpak/app")
                .join(id)
                .join("current")
                .exists()
        {
            return true;
        }
        if !Path::new("/.flatpak-info").is_file() && discovery::program("flatpak").is_none() {
            return false;
        }
        let mut command = if Path::new("/.flatpak-info").is_file() {
            let mut cmd = Command::new("flatpak-spawn");
            cmd.args(["--host", "flatpak", "info", id]);
            cmd
        } else {
            let mut cmd = Command::new("flatpak");
            cmd.args(["info", id]);
            cmd
        };
        let Ok(mut child) = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn read_dir_names(&self, dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .take(512)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn home(&self) -> Option<PathBuf> {
        platform::home()
    }

    fn env_var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }
}

fn scoop_shim_target(exe: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let shim = Path::new(exe).with_extension("shim");
    let text = std::fs::read_to_string(shim).ok()?;
    let line = text.lines().find_map(|l| l.trim().strip_prefix("path"))?;
    let target = line
        .trim_start()
        .strip_prefix('=')?
        .trim()
        .trim_matches('"');
    Path::new(target).is_file().then(|| target.to_owned())
}

pub fn detect_emulators(env: &dyn DetectEnv) -> Vec<DetectedEmulator> {
    detect_emulators_with_data(env, None)
}

pub fn detect_emulators_with_data(
    env: &dyn DetectEnv,
    data_dir: Option<&Path>,
) -> Vec<DetectedEmulator> {
    definitions()
        .iter()
        .filter(|def| def.id != "custom")
        .filter_map(|def| detect_one(env, def, data_dir))
        .collect()
}

fn detect_one(
    env: &dyn DetectEnv,
    def: &EmulatorDefinition,
    data_dir: Option<&Path>,
) -> Option<DetectedEmulator> {
    if let Some(dir) = data_dir
        && let Some(managed) = super::install::managed_executable(dir, def.id)
    {
        return Some(DetectedEmulator {
            definition_id: def.id.into(),
            name: def.name.into(),
            executable: managed.to_string_lossy().into_owned(),
            launch_kind: LaunchKind::Native,
            flatpak_id: None,
            source: "Raesir".into(),
        });
    }

    let binaries = if cfg!(windows) {
        def.windows_binaries
    } else {
        def.linux_binaries
    };

    if let Some(exe) = binaries.iter().find_map(|bin| env.which(bin)) {
        return Some(DetectedEmulator {
            definition_id: def.id.into(),
            name: def.name.into(),
            executable: exe,
            launch_kind: LaunchKind::Native,
            flatpak_id: None,
            source: "PATH".into(),
        });
    }

    if cfg!(windows) {
        if let Some((exe, source)) = detect_windows_install(env, def) {
            return Some(DetectedEmulator {
                definition_id: def.id.into(),
                name: def.name.into(),
                executable: exe,
                launch_kind: LaunchKind::Native,
                flatpak_id: None,
                source,
            });
        }
        return None;
    }

    if let Some(appimage) = detect_linux_appimage(env, def) {
        return Some(DetectedEmulator {
            definition_id: def.id.into(),
            name: def.name.into(),
            executable: appimage,
            launch_kind: LaunchKind::Native,
            flatpak_id: None,
            source: "AppImage".into(),
        });
    }

    for &flatpak_id in def.flatpak_ids {
        if env.flatpak_installed(flatpak_id) {
            return Some(DetectedEmulator {
                definition_id: def.id.into(),
                name: def.name.into(),
                executable: "flatpak".into(),
                launch_kind: LaunchKind::Flatpak,
                flatpak_id: Some(flatpak_id.into()),
                source: "Flatpak".into(),
            });
        }
    }

    None
}

fn matches_appimage_name(name: &str, prefixes: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(".appimage") {
        return false;
    }
    prefixes.iter().any(|prefix| {
        lower.starts_with(prefix)
            && lower
                .as_bytes()
                .get(prefix.len())
                .is_none_or(|b| !b.is_ascii_alphanumeric())
    })
}

fn detect_linux_appimage(env: &dyn DetectEnv, def: &EmulatorDefinition) -> Option<String> {
    if def.appimage_prefixes.is_empty() {
        return None;
    }
    let home = env.home()?;
    let search_dirs = [
        home.join("Applications"),
        home.join("AppImages"),
        home.join(".local/bin"),
        home.join("Emulation/tools/launchers"),
        home.join("Downloads"),
        home.join("Desktop"),
    ];
    for dir in &search_dirs {
        let mut names = env.read_dir_names(dir);
        names.sort();
        for name in &names {
            if matches_appimage_name(name, def.appimage_prefixes) {
                let path = dir.join(name);
                if env.is_file(&path) {
                    return Some(path.to_string_lossy().into_owned());
                }
            }
        }
        if dir == &home.join("Applications") || dir == &home.join("AppImages") {
            for sub in &names {
                let sub_dir = dir.join(sub);
                let mut nested = env.read_dir_names(&sub_dir);
                nested.sort();
                for name in nested {
                    if matches_appimage_name(&name, def.appimage_prefixes) {
                        let path = sub_dir.join(&name);
                        if env.is_file(&path) {
                            return Some(path.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
    }
    None
}

fn detect_windows_install(env: &dyn DetectEnv, def: &EmulatorDefinition) -> Option<(String, String)> {
    let local = env.env_var("LOCALAPPDATA");
    let mut bases: Vec<(PathBuf, &str)> = Vec::new();
    if let Some(p) = env.env_var("ProgramFiles") {
        bases.push((PathBuf::from(p), "Program Files"));
    }
    if let Some(p) = env.env_var("ProgramFiles(x86)") {
        bases.push((PathBuf::from(p), "Program Files (x86)"));
    }
    if let Some(p) = &local {
        bases.push((PathBuf::from(p).join("Programs"), "AppData\\Local\\Programs"));
        bases.push((PathBuf::from(p), "AppData\\Local"));
    }
    if let Some(p) = env.env_var("APPDATA") {
        bases.push((PathBuf::from(p), "AppData\\Roaming"));
    }
    let drive = env.env_var("SystemDrive").unwrap_or_else(|| "C:".into());
    bases.push((PathBuf::from(format!("{drive}\\")), "Drive root"));

    for (base, source) in bases {
        for &folder in def.windows_folders {
            for &bin in def.windows_binaries {
                let candidate = base.join(folder).join(bin);
                if env.is_file(&candidate) {
                    return Some((candidate.to_string_lossy().into_owned(), source.into()));
                }
            }
        }
    }

    let mut scoop_roots = Vec::new();
    if let Some(scoop) = env.env_var("SCOOP") {
        scoop_roots.push(PathBuf::from(scoop).join("apps"));
    } else if let Some(home) = env.home() {
        scoop_roots.push(home.join("scoop/apps"));
    }
    if let Some(global) = env.env_var("SCOOP_GLOBAL") {
        scoop_roots.push(PathBuf::from(global).join("apps"));
    }
    for apps in scoop_roots {
        for &folder in def.windows_folders {
            let lower = folder.to_ascii_lowercase();
            for &bin in def.windows_binaries {
                let candidate = apps.join(&lower).join("current").join(bin);
                if env.is_file(&candidate) {
                    return Some((candidate.to_string_lossy().into_owned(), "Scoop".into()));
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[derive(Default)]
    struct FakeEnv {
        bins: HashMap<String, String>,
        flatpaks: HashSet<String>,
        files: HashSet<PathBuf>,
        dirs: HashMap<PathBuf, Vec<String>>,
        home: Option<PathBuf>,
        vars: HashMap<String, String>,
    }

    impl DetectEnv for FakeEnv {
        fn which(&self, name: &str) -> Option<String> {
            self.bins.get(name).cloned()
        }
        fn flatpak_installed(&self, id: &str) -> bool {
            self.flatpaks.contains(id)
        }
        fn is_file(&self, path: &Path) -> bool {
            self.files.contains(path)
        }
        fn read_dir_names(&self, dir: &Path) -> Vec<String> {
            self.dirs.get(dir).cloned().unwrap_or_default()
        }
        fn home(&self) -> Option<PathBuf> {
            self.home.clone()
        }
        fn env_var(&self, key: &str) -> Option<String> {
            self.vars.get(key).cloned()
        }
    }

    #[cfg(unix)]
    #[test]
    fn detects_path_appimage_and_flatpak_without_confusing_kde_dolphin() {
        let mut env = FakeEnv {
            home: Some(PathBuf::from("/home/player")),
            ..Default::default()
        };
        env.bins.insert("dolphin".into(), "/usr/bin/dolphin".into());
        assert!(detect_emulators(&env).is_empty());

        env.dirs.insert(
            PathBuf::from("/home/player/Applications"),
            vec!["Eden-Linux-v0.0.4.AppImage".into()],
        );
        env.files.insert(PathBuf::from(
            "/home/player/Applications/Eden-Linux-v0.0.4.AppImage",
        ));
        env.flatpaks.insert("io.github.ryubing.Ryubing".into());
        env.flatpaks.insert("org.azahar_emu.Azahar".into());
        env.flatpaks.insert("org.DolphinEmu.dolphin-emu".into());
        env.bins.insert("kenjinx".into(), "/usr/local/bin/kenjinx".into());
        env.bins.insert("cemu".into(), "/usr/bin/cemu".into());
        env.bins.insert("melonDS".into(), "/usr/bin/melonDS".into());
        env.bins.insert("mgba-qt".into(), "/usr/bin/mgba-qt".into());

        let found = detect_emulators(&env);
        let summary: Vec<_> = found
            .iter()
            .map(|d| (d.definition_id.as_str(), d.launch_kind, d.source.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                ("eden", LaunchKind::Native, "AppImage"),
                ("ryubing", LaunchKind::Flatpak, "Flatpak"),
                ("kenji_nx", LaunchKind::Native, "PATH"),
                ("cemu", LaunchKind::Native, "PATH"),
                ("azahar", LaunchKind::Flatpak, "Flatpak"),
                ("dolphin", LaunchKind::Flatpak, "Flatpak"),
                ("melonds", LaunchKind::Native, "PATH"),
                ("mgba", LaunchKind::Native, "PATH"),
            ]
        );
    }
}
