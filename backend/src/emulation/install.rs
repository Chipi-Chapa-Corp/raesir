use super::{
    catalog::{LaunchKind, definition},
    detect::DetectedEmulator,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallSource {
    Flathub {
        app_id: &'static str,
    },
    ForgejoAppImage {
        api_url: &'static str,
        x86_64_suffix: &'static str,
        aarch64_suffix: &'static str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmulatorInstallSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub console_label: &'static str,
    pub source: InstallSource,
}

const LINUX_INSTALL_SPECS: &[EmulatorInstallSpec] = &[
    EmulatorInstallSpec {
        id: "eden",
        name: "Eden",
        console_label: "Nintendo Switch",
        source: InstallSource::ForgejoAppImage {
            api_url: "https://git.eden-emu.dev/api/v1/repos/eden-emu/eden/releases?limit=1",
            x86_64_suffix: "amd64-gcc-standard.AppImage",
            aarch64_suffix: "aarch64-gcc-standard.AppImage",
        },
    },
    EmulatorInstallSpec {
        id: "cemu",
        name: "Cemu",
        console_label: "Wii U",
        source: InstallSource::ForgejoAppImage {
            api_url: "https://api.github.com/repos/cemu-project/Cemu/releases/latest",
            x86_64_suffix: "-x86_64.AppImage",
            aarch64_suffix: "-aarch64.AppImage",
        },
    },
    EmulatorInstallSpec {
        id: "azahar",
        name: "Azahar",
        console_label: "Nintendo 3DS",
        source: InstallSource::Flathub {
            app_id: "org.azahar_emu.Azahar",
        },
    },
    EmulatorInstallSpec {
        id: "dolphin",
        name: "Dolphin",
        console_label: "GameCube / Wii",
        source: InstallSource::Flathub {
            app_id: "org.DolphinEmu.dolphin-emu",
        },
    },
    EmulatorInstallSpec {
        id: "melonds",
        name: "melonDS",
        console_label: "Nintendo DS",
        source: InstallSource::Flathub {
            app_id: "net.kuribo64.melonDS",
        },
    },
    EmulatorInstallSpec {
        id: "mgba",
        name: "mGBA",
        console_label: "Game Boy / GBA",
        source: InstallSource::Flathub {
            app_id: "io.mgba.mGBA",
        },
    },
    EmulatorInstallSpec {
        id: "pcsx2",
        name: "PCSX2",
        console_label: "PlayStation 2",
        source: InstallSource::ForgejoAppImage {
            api_url: "https://api.github.com/repos/PCSX2/pcsx2/releases/latest",
            x86_64_suffix: "-linux-appimage-x64-Qt.AppImage",
            aarch64_suffix: "-linux-appimage-arm64-Qt.AppImage",
        },
    },
    EmulatorInstallSpec {
        id: "duckstation",
        name: "DuckStation",
        console_label: "PlayStation",
        source: InstallSource::ForgejoAppImage {
            api_url: "https://api.github.com/repos/stenzek/duckstation/releases/tags/preview",
            x86_64_suffix: "-x64.AppImage",
            aarch64_suffix: "-arm64.AppImage",
        },
    },
    EmulatorInstallSpec {
        id: "ppsspp",
        name: "PPSSPP",
        console_label: "PSP",
        source: InstallSource::Flathub {
            app_id: "org.ppsspp.PPSSPP",
        },
    },
    EmulatorInstallSpec {
        id: "rpcs3",
        name: "RPCS3",
        console_label: "PlayStation 3",
        source: InstallSource::ForgejoAppImage {
            api_url: "https://api.github.com/repos/RPCS3/rpcs3-binaries-linux/releases/latest",
            x86_64_suffix: "_linux64.AppImage",
            aarch64_suffix: "_linux_aarch64.AppImage",
        },
    },
    EmulatorInstallSpec {
        id: "shadps4",
        name: "shadPS4",
        console_label: "PlayStation 4",
        source: InstallSource::Flathub {
            app_id: "net.shadps4.shadPS4",
        },
    },
    EmulatorInstallSpec {
        id: "retroarch",
        name: "RetroArch",
        console_label: "Multi-System",
        source: InstallSource::Flathub {
            app_id: "org.libretro.RetroArch",
        },
    },
];

pub fn install_specs() -> &'static [EmulatorInstallSpec] {
    if cfg!(target_os = "linux") {
        LINUX_INSTALL_SPECS
    } else {
        &[]
    }
}

pub fn install_spec(def_id: &str) -> Option<&'static EmulatorInstallSpec> {
    install_specs().iter().find(|s| s.id == def_id)
}

pub fn installable(def_id: &str) -> bool {
    install_spec(def_id).is_some()
}

pub fn managed_dir(data_dir: &Path, def_id: &str) -> PathBuf {
    data_dir.join("tools/emulators").join(def_id)
}

pub fn managed_executable(data_dir: &Path, def_id: &str) -> Option<PathBuf> {
    let dir = managed_dir(data_dir, def_id);
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".appimage"))
        })
        .collect();
    entries.sort();
    entries.pop()
}

fn flatpak_command() -> Command {
    if Path::new("/.flatpak-info").is_file() {
        let mut cmd = Command::new("flatpak-spawn");
        cmd.args(["--host", "flatpak"]);
        cmd
    } else {
        Command::new("flatpak")
    }
}

fn run_flatpak(args: &[&str]) -> Result<(), String> {
    let output = flatpak_command()
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run flatpak: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    Err(if detail.is_empty() {
        format!("flatpak exited with {}", output.status)
    } else {
        detail
    })
}

pub fn pick_release_asset(
    release: &serde_json::Value,
    target_suffix: &str,
) -> Option<(String, String)> {
    let assets = release.get("assets")?.as_array()?;
    let suffix_lower = target_suffix.to_ascii_lowercase();
    for asset in assets {
        let name = asset.get("name")?.as_str()?;
        let url = asset.get("browser_download_url")?.as_str()?;
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(&suffix_lower) && !lower.ends_with(".zsync") {
            return Some((name.to_owned(), url.to_owned()));
        }
    }
    None
}

pub fn install_emulator(data_dir: &Path, def_id: &str) -> Result<DetectedEmulator, String> {
    let spec = install_spec(def_id)
        .ok_or_else(|| format!("Automatic install is not available for {def_id}"))?;
    let def_name = definition(def_id).map_or(spec.name, |d| d.name);

    match spec.source {
        InstallSource::Flathub { app_id } => {
            let _ = run_flatpak(&[
                "remote-add",
                "--user",
                "--if-not-exists",
                "flathub",
                "https://flathub.org/repo/flathub.flatpakrepo",
            ]);
            run_flatpak(&["install", "--user", "-y", "--noninteractive", "flathub", app_id])?;
            Ok(DetectedEmulator {
                definition_id: def_id.into(),
                name: def_name.into(),
                executable: "flatpak".into(),
                launch_kind: LaunchKind::Flatpak,
                flatpak_id: Some(app_id.into()),
                source: "Flatpak".into(),
            })
        }
        InstallSource::ForgejoAppImage {
            api_url,
            x86_64_suffix,
            aarch64_suffix,
        } => {
            let suffix = if cfg!(target_arch = "aarch64") {
                aarch64_suffix
            } else {
                x86_64_suffix
            };
            let client = crate::http::client()?;
            let releases: serde_json::Value = client
                .get(api_url)
                .timeout(Duration::from_secs(600))
                .header(reqwest::header::USER_AGENT, "raesir")
                .send()
                .map_err(|e| format!("Could not check {} release: {e}", spec.name))?
                .error_for_status()
                .map_err(|e| format!("Could not check {} release: {e}", spec.name))?
                .json()
                .map_err(|e| format!("Invalid release metadata for {}: {e}", spec.name))?;
            let latest = releases
                .as_array()
                .and_then(|arr| arr.first())
                .unwrap_or(&releases);
            let picked = if def_id == "eden"
                && !cfg!(target_arch = "aarch64")
                && super::setup::is_steam_deck()
            {
                pick_release_asset(latest, "steamdeck-gcc-standard.AppImage")
                    .or_else(|| pick_release_asset(latest, suffix))
            } else {
                pick_release_asset(latest, suffix)
            };
            let (filename, url) = picked.ok_or_else(|| {
                format!("No compatible Linux AppImage found in latest {} release", spec.name)
            })?;

            let dir = managed_dir(data_dir, def_id);
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let dest = dir.join(&filename);
            let mut resp = client
                .get(&url)
                .timeout(Duration::from_secs(600))
                .header(reqwest::header::USER_AGENT, "raesir")
                .send()
                .map_err(|e| format!("Download failed for {}: {e}", spec.name))?
                .error_for_status()
                .map_err(|e| format!("Download failed for {}: {e}", spec.name))?;

            let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
            std::io::copy(&mut resp, &mut tmp).map_err(|e| e.to_string())?;
            tmp.flush().map_err(|e| e.to_string())?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let perms = fs::Permissions::from_mode(0o755);
                fs::set_permissions(tmp.path(), perms).map_err(|e| e.to_string())?;
            }

            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p != tmp.path()
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".appimage"))
                    {
                        let _ = fs::remove_file(p);
                    }
                }
            }

            tmp.persist(&dest).map_err(|e| e.to_string())?;
            let _ = super::setup::auto_configure_emulator(def_id);
            Ok(DetectedEmulator {
                definition_id: def_id.into(),
                name: def_name.into(),
                executable: dest.to_string_lossy().into_owned(),
                launch_kind: LaunchKind::Native,
                flatpak_id: None,
                source: "Raesir".into(),
            })
        }
    }
}

pub fn uninstall_emulator(data_dir: &Path, def_id: &str) -> Result<(), String> {
    let dir = managed_dir(data_dir, def_id);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        return Ok(());
    }
    if let Some(spec) = install_spec(def_id)
        && let InstallSource::Flathub { app_id } = spec.source
    {
        run_flatpak(&["uninstall", "--user", "-y", "--noninteractive", app_id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_expected_appimage_asset_ignoring_zsync() {
        let release = serde_json::json!({
            "assets": [
                {
                    "name": "Eden-Linux-v0.2.1-amd64-gcc-standard.AppImage.zsync",
                    "browser_download_url": "https://example.invalid/eden.zsync"
                },
                {
                    "name": "Eden-Linux-v0.2.1-amd64-gcc-standard.AppImage",
                    "browser_download_url": "https://example.invalid/eden.AppImage"
                }
            ]
        });
        let picked = pick_release_asset(&release, "amd64-gcc-standard.AppImage").unwrap();
        assert_eq!(picked.0, "Eden-Linux-v0.2.1-amd64-gcc-standard.AppImage");
        assert_eq!(picked.1, "https://example.invalid/eden.AppImage");
    }

    #[test]
    fn managed_executable_finds_installed_appimage() {
        let dir = tempfile::tempdir().unwrap();
        let emu_dir = managed_dir(dir.path(), "eden");
        fs::create_dir_all(&emu_dir).unwrap();
        let appimage = emu_dir.join("Eden-Linux-v0.2.1-amd64-gcc-standard.AppImage");
        fs::write(&appimage, b"stub").unwrap();
        assert_eq!(managed_executable(dir.path(), "eden"), Some(appimage));
    }
}
