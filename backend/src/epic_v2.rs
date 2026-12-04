use crate::{catalog, discovery, ferestre, http, model::GameAction, platform, storage};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const DOWNLOAD_URL: &str = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncher-x86_64.AppImage";
pub const APPIMAGE_NAME: &str = "EpicGamesLauncher-x86_64.AppImage";
pub const FLATPAK_IDS: [&str; 2] = ["com.epicgames.eglv2", "com.epicgames.launcher"];
const DOWNLOAD_LIMIT: u64 = 512 * 1024 * 1024;
const ELF_MAGIC: [u8; 4] = *b"\x7fELF";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherInstall {
    Binary { path: PathBuf, managed: bool },
    Flatpak { app_id: &'static str },
    Desktop { program: String, args: Vec<String> },
}

impl LauncherInstall {
    pub fn display_path(&self) -> String {
        match self {
            Self::Binary { path, .. } => path.to_string_lossy().into_owned(),
            Self::Flatpak { app_id } => format!("flatpak:{app_id}"),
            Self::Desktop { program, .. } => program.clone(),
        }
    }

    pub fn is_managed(&self) -> bool {
        matches!(self, Self::Binary { managed: true, .. })
    }
}

pub const fn managed_install_supported() -> bool {
    cfg!(all(target_os = "linux", target_arch = "x86_64"))
}

fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && Path::new("/.flatpak-info").is_file()
}

fn managed_data_dir() -> Option<PathBuf> {
    if !managed_install_supported() {
        return None;
    }
    let home = platform::home()?;
    Some(ferestre::host_dir(&home, "XDG_DATA_HOME", ".local/share"))
}

fn install_directories(data_dir: &Path) -> impl Iterator<Item = PathBuf> {
    [storage::APP_ID]
        .into_iter()
        .chain(storage::PREVIOUS_APP_IDS)
        .map(move |id| data_dir.join(id).join("epic-v2"))
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|metadata| {
        #[cfg(unix)]
        let executable = metadata.permissions().mode() & 0o111 != 0;
        #[cfg(not(unix))]
        let executable = true;
        metadata.is_file() && executable
    })
}

pub fn managed_binary_in(data_dir: &Path) -> Option<PathBuf> {
    install_directories(data_dir)
        .map(|dir| dir.join(APPIMAGE_NAME))
        .find(|path| is_executable_file(path))
}

pub fn managed_binary() -> Option<PathBuf> {
    managed_binary_in(&managed_data_dir()?)
}

pub fn managed_installed() -> bool {
    managed_binary().is_some()
}

pub fn binary_from_custom_path(path: &Path) -> Option<PathBuf> {
    if is_executable_file(path) {
        return Some(path.to_path_buf());
    }
    if path.is_dir() {
        for name in [APPIMAGE_NAME, "EpicGamesLauncher", "epic-games-launcher"] {
            let candidate = path.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn flatpak_installed(app_id: &str) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    if Path::new("/var/lib/flatpak/exports/bin")
        .join(app_id)
        .is_file()
    {
        return true;
    }
    platform::home().is_some_and(|home| {
        home.join(".local/share/flatpak/exports/bin")
            .join(app_id)
            .is_file()
    })
}

pub fn discover_launcher(custom_path: Option<&Path>) -> Option<LauncherInstall> {
    if let Some(path) = custom_path
        && let Some(binary) = binary_from_custom_path(path)
    {
        return Some(LauncherInstall::Binary {
            path: binary,
            managed: false,
        });
    }
    if let Some(binary) = managed_binary() {
        return Some(LauncherInstall::Binary {
            path: binary,
            managed: true,
        });
    }
    for app_id in FLATPAK_IDS {
        if flatpak_installed(app_id) {
            return Some(LauncherInstall::Flatpak { app_id });
        }
    }
    for needle in ["eglv2", "epic-games-launcher"] {
        if let Some((program, args)) = discovery::desktop_command(needle) {
            return Some(LauncherInstall::Desktop { program, args });
        }
    }
    None
}

pub fn action_for_uri(uri: &str, custom_path: Option<&Path>) -> GameAction {
    if let Some(launcher) = discover_launcher(custom_path) {
        match launcher {
            LauncherInstall::Binary { path, .. } => {
                let program = path.to_string_lossy().into_owned();
                if in_flatpak() {
                    return catalog::command(
                        "Epic v2",
                        "flatpak-spawn".into(),
                        vec!["--host".into(), program, uri.into()],
                    );
                }
                return catalog::command("Epic v2", program, vec![uri.into()]);
            }
            LauncherInstall::Flatpak { app_id } => {
                if in_flatpak() {
                    return catalog::command(
                        "Epic v2",
                        "flatpak-spawn".into(),
                        vec![
                            "--host".into(),
                            "flatpak".into(),
                            "run".into(),
                            app_id.into(),
                            uri.into(),
                        ],
                    );
                }
                return catalog::command(
                    "Epic v2",
                    "flatpak".into(),
                    vec!["run".into(), app_id.into(), uri.into()],
                );
            }
            LauncherInstall::Desktop { program, mut args } => {
                args.push(uri.into());
                return catalog::command("Epic v2", program, args);
            }
        }
    }
    catalog::url("Epic v2", uri.into())
}

fn lease(dir: &Path) -> Result<fs::File, String> {
    fs::create_dir_all(dir)
        .map_err(|err| format!("Could not create Epic v2 directory: {err}"))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("install.lock"))
        .map_err(|err| format!("Could not open Epic v2 installation lock: {err}"))?;
    lock.try_lock()
        .map_err(|_| "Epic v2 setup is already running".to_owned())?;
    Ok(lock)
}

fn extract_version(url: &str) -> Option<String> {
    let segment = url.split("/Builds/EGLv2/").nth(1)?.split('/').next()?;
    let decoded = segment.replace("%2B", "+").replace("%2b", "+");
    (!decoded.is_empty() && decoded.len() <= 64).then_some(decoded)
}

pub fn install() -> Result<PathBuf, String> {
    if !managed_install_supported() {
        return Err("Managed Epic v2 installation is only supported on Linux x86_64".into());
    }
    let data = managed_data_dir().ok_or("Could not find the host data directory")?;
    install_in(&data, DOWNLOAD_URL)
}

pub fn install_in(data_dir: &Path, url: &str) -> Result<PathBuf, String> {
    let is_loopback = url.starts_with("http://127.0.0.1:");
    if !is_loopback && http::network_disabled() {
        return Err("Network access is disabled in this diagnostic profile".into());
    }
    let dir = data_dir.join(storage::APP_ID).join("epic-v2");
    let _lease = lease(&dir)?;
    let client = if is_loopback {
        http::client()?
    } else {
        http::https_only()?
    };
    let response = client
        .get(url)
        .timeout(Duration::from_secs(600))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|err| format!("Could not download Epic Games Launcher v2: {err}"))?;
    let final_url = response.url().to_string();
    let mut staged = tempfile::NamedTempFile::new_in(&dir)
        .map_err(|err| format!("Could not stage Epic Games Launcher v2: {err}"))?;
    use io::Read;
    let size = io::copy(&mut response.take(DOWNLOAD_LIMIT + 1), staged.as_file_mut())
        .map_err(|err| format!("Could not save Epic Games Launcher v2: {err}"))?;
    if size < ELF_MAGIC.len() as u64 {
        return Err("Downloaded Epic Games Launcher v2 file is incomplete".into());
    }
    if size > DOWNLOAD_LIMIT {
        return Err("Epic Games Launcher v2 download exceeds the size limit".into());
    }
    let mut header = [0u8; 4];
    use io::Seek;
    staged
        .as_file_mut()
        .seek(io::SeekFrom::Start(0))
        .and_then(|_| staged.as_file_mut().read_exact(&mut header))
        .map_err(|err| format!("Could not verify Epic Games Launcher v2 binary: {err}"))?;
    if header != ELF_MAGIC {
        return Err("Downloaded Epic Games Launcher v2 file is not a valid Linux AppImage".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("Could not mark Epic Games Launcher v2 executable: {err}"))?;
    }
    let target = dir.join(APPIMAGE_NAME);
    staged
        .persist(&target)
        .map_err(|err| format!("Could not install Epic Games Launcher v2: {err}"))?;
    if let Some(version) = extract_version(&final_url) {
        let _ = fs::write(dir.join("version"), version);
    }
    Ok(target)
}

pub fn uninstall() -> Result<bool, String> {
    let data = managed_data_dir().ok_or("Could not find the host data directory")?;
    uninstall_in(&data)
}

pub fn uninstall_in(data_dir: &Path) -> Result<bool, String> {
    let current = data_dir.join(storage::APP_ID).join("epic-v2");
    let _lease = lease(&current)?;
    let mut removed = false;
    for dir in install_directories(data_dir) {
        for name in [APPIMAGE_NAME, "version"] {
            let file = dir.join(name);
            if file.is_file() {
                fs::remove_file(&file)
                    .map_err(|err| format!("Could not remove {}: {err}", file.display()))?;
                if name == APPIMAGE_NAME {
                    removed = true;
                }
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn install_and_uninstall_managed_appimage_round_trip() {
        let payload = b"\x7fELF\x02\x01\x01\x00epic-v2-fixture-appimage".to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = payload.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = [0u8; 512];
            let _ = stream.read(&mut req);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });

        let data = tempfile::tempdir().unwrap();
        assert_eq!(managed_binary_in(data.path()), None);
        let url = format!("http://127.0.0.1:{port}/Builds/EGLv2/0.128.0%2Bg2056f81/Linux/{APPIMAGE_NAME}");
        let installed = install_in(data.path(), &url).unwrap();
        server.join().unwrap();

        assert_eq!(managed_binary_in(data.path()), Some(installed.clone()));
        assert_eq!(fs::read(&installed).unwrap(), payload);
        assert_eq!(
            fs::read_to_string(installed.with_file_name("version")).unwrap(),
            "0.128.0+g2056f81"
        );

        assert!(uninstall_in(data.path()).unwrap());
        assert_eq!(managed_binary_in(data.path()), None);
        assert!(!uninstall_in(data.path()).unwrap());
    }

    #[test]
    fn install_rejects_non_elf_payloads() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = [0u8; 512];
            let _ = stream.read(&mut req);
            let body = b"<html>error page</html>";
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });

        let data = tempfile::tempdir().unwrap();
        let err = install_in(data.path(), &format!("http://127.0.0.1:{port}/bad")).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("valid Linux AppImage"), "{err}");
        assert_eq!(managed_binary_in(data.path()), None);
    }

    #[test]
    #[ignore = "downloads the live Epic Games Launcher v2 AppImage from Epic"]
    fn live_install_and_uninstall_from_epic() {
        let data = tempfile::tempdir().unwrap();
        let installed = install_in(data.path(), DOWNLOAD_URL).unwrap();
        assert_eq!(managed_binary_in(data.path()), Some(installed.clone()));
        let size = fs::metadata(&installed).unwrap().len();
        assert!(size > 50 * 1024 * 1024, "unexpected AppImage size: {size}");
        let version = fs::read_to_string(installed.with_file_name("version")).unwrap_or_default();
        eprintln!("Installed Epic v2 {version} ({size} bytes) at {}", installed.display());
        assert!(uninstall_in(data.path()).unwrap());
        assert_eq!(managed_binary_in(data.path()), None);
        assert!(!installed.exists());
    }
}
