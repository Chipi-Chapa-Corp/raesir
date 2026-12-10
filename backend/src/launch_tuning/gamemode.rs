use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameModeInstallState {
    NotInstalled,
    System,
    Managed,
}

impl GameModeInstallState {
    pub fn available(self) -> bool {
        !matches!(self, Self::NotInstalled)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ManagedMarker {
    method: String,
}

pub fn managed_root(data_dir: &Path) -> PathBuf {
    data_dir.join("tools/gamemode")
}

fn marker_path(data_dir: &Path) -> PathBuf {
    managed_root(data_dir).join("installed.json")
}

pub fn daemon_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        if crate::discovery::program("gamemoded").is_some() {
            return true;
        }
        for path in [
            "/usr/bin/gamemoded",
            "/usr/local/bin/gamemoded",
            "/run/host/usr/bin/gamemoded",
            "/run/host/usr/local/bin/gamemoded",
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

pub fn runner_binary() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Some(bin) = crate::discovery::program("gamemoderun") {
            return Some(bin);
        }
        for path in ["/usr/bin/gamemoderun", "/run/host/usr/bin/gamemoderun"] {
            if Path::new(path).is_file() {
                return Some(path.to_owned());
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn detect_state(data_dir: &Path) -> GameModeInstallState {
    let present = daemon_available() && runner_binary().is_some();
    if marker_path(data_dir).is_file() && present {
        return GameModeInstallState::Managed;
    }
    if present {
        return GameModeInstallState::System;
    }
    GameModeInstallState::NotInstalled
}

#[cfg(target_os = "linux")]
fn host_command(program: &str, args: &[&str]) -> std::process::Command {
    if Path::new("/.flatpak-info").is_file() {
        let mut cmd = std::process::Command::new("flatpak-spawn");
        cmd.arg("--host").arg(program).args(args);
        cmd
    } else {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args);
        cmd
    }
}

#[cfg(target_os = "linux")]
fn has_host_pkcon() -> bool {
    if Path::new("/run/host/usr/bin/pkcon").is_file() || Path::new("/usr/bin/pkcon").is_file() {
        return true;
    }
    crate::discovery::program("pkcon").is_some()
}

#[cfg(target_os = "linux")]
fn is_ostree_system() -> bool {
    Path::new("/run/ostree-booted").exists() || Path::new("/run/host/run/ostree-booted").exists()
}

#[cfg(target_os = "linux")]
pub fn install_managed(data_dir: &Path) -> Result<(), String> {
    use std::process::Stdio;
    if detect_state(data_dir).available() {
        return Ok(());
    }
    if is_ostree_system() {
        return Err(
            "Install gamemode through your system image (e.g. rpm-ostree install gamemode).".into(),
        );
    }
    if !has_host_pkcon() {
        return Err("PackageKit (pkcon) is unavailable. Install gamemode via your distro package manager.".into());
    }
    let output = host_command("pkcon", &["install", "-y", "gamemode"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run pkcon to install GameMode: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if detail.is_empty() {
            format!("GameMode installation failed (exit {}).", output.status)
        } else {
            format!("GameMode installation failed: {detail}")
        });
    }
    let dir = managed_root(data_dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::storage::write_json(
        &marker_path(data_dir),
        &ManagedMarker {
            method: "pkcon".into(),
        },
    )?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn install_managed(_data_dir: &Path) -> Result<(), String> {
    Err("GameMode is only supported on Linux".into())
}

#[cfg(target_os = "linux")]
pub fn uninstall_managed(data_dir: &Path) -> Result<(), String> {
    use std::process::Stdio;
    let marker = marker_path(data_dir);
    if marker.is_file() && has_host_pkcon() && !is_ostree_system() {
        let output = host_command("pkcon", &["remove", "-y", "gamemode"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Could not run pkcon to remove GameMode: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if stderr.is_empty() {
                format!("GameMode removal failed (exit {}).", output.status)
            } else {
                format!("GameMode removal failed: {stderr}")
            });
        }
    }
    let root = managed_root(data_dir);
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn uninstall_managed(_data_dir: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_path_lives_under_managed_tools_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = managed_root(dir.path());
        assert_eq!(root, dir.path().join("tools/gamemode"));
        assert_eq!(marker_path(dir.path()), root.join("installed.json"));
    }

    #[test]
    fn uninstall_cleans_up_marker_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = managed_root(dir.path());
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("note.txt"), "ok").unwrap();
        uninstall_managed(dir.path()).unwrap();
        assert!(!root.exists());
    }
}
