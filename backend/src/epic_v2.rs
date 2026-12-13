pub mod downloads;
pub mod inspector;

use crate::{catalog, discovery, ferestre, http, model::GameAction, platform, storage};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

pub const DOWNLOAD_URL: &str = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncher-x86_64.AppImage";
pub const APPIMAGE_NAME: &str = "EpicGamesLauncher-x86_64.AppImage";
pub const FLATPAK_IDS: [&str; 2] = ["com.epicgames.eglv2", "com.epicgames.launcher"];
pub const RUNTIME_JOB: &str = "epic_v2:runtime";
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

pub(crate) fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && Path::new("/.flatpak-info").is_file()
}

fn managed_data_dir() -> Option<PathBuf> {
    if !managed_install_supported() {
        return None;
    }
    let home = platform::home()?;
    Some(ferestre::host_dir(&home, "XDG_DATA_HOME", ".local/share"))
}

pub(crate) fn inspector_port_file() -> Option<PathBuf> {
    Some(
        managed_data_dir()?
            .join(storage::APP_ID)
            .join("epic-v2")
            .join("inspector.port"),
    )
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
        for name in [
            APPIMAGE_NAME,
            "EpicGamesLauncher.exe",
            "EpicGamesLauncher",
            "epic-games-launcher",
        ] {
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

fn fuse2_available() -> bool {
    cfg!(target_os = "linux")
        && Path::new("/dev/fuse").exists()
        && discovery::program("fusermount").is_some()
}

fn is_appimage(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
}

fn needs_extract_and_run(path: &Path) -> bool {
    is_appimage(path) && (in_flatpak() || !fuse2_available())
}

pub fn profile_dirs(custom_path: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |dir: PathBuf| {
        if dir.is_dir() && seen.insert(crate::epic::key(&dir)) {
            dirs.push(dir);
        }
    };
    if let Some(custom) = custom_path
        && custom.is_dir()
        && (custom.join("api.json").is_file()
            || custom.join("installations.jsonl").is_file()
            || custom.join("cache/prod").is_dir()
            || custom.join("auth").is_dir())
    {
        push(custom.to_path_buf());
    }
    if let Some(home) = platform::home() {
        push(ferestre::host_dir(&home, "XDG_DATA_HOME", ".local/share").join("com.epicgames.eglv2"));
        push(ferestre::host_dir(&home, "XDG_CONFIG_HOME", ".config").join("com.epicgames.eglv2"));
        for suffix in [
            ".var/app/com.epicgames.eglv2/data/com.epicgames.eglv2",
            ".var/app/com.epicgames.eglv2/config/com.epicgames.eglv2",
            ".var/app/com.epicgames.launcher/data/com.epicgames.eglv2",
            ".var/app/com.epicgames.launcher/config/com.epicgames.eglv2",
            "AppData/Local/com.epicgames.eglv2",
        ] {
            push(home.join(suffix));
        }
    }
    dirs
}

fn account_stamps(custom_path: Option<&Path>) -> Vec<(PathBuf, SystemTime)> {
    let mut stamps = Vec::new();
    for dir in profile_dirs(custom_path) {
        let auth_dir = dir.join("auth");
        if let Ok(entries) = fs::read_dir(&auth_dir) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata()
                    && meta.is_file()
                    && let Ok(modified) = meta.modified()
                {
                    stamps.push((entry.path(), modified));
                }
            }
        }
        for account in discovery::children(&dir.join("cache/prod/account")) {
            let library = account.join("library-cache.json");
            if let Ok(meta) = fs::metadata(&library)
                && let Ok(modified) = meta.modified()
            {
                stamps.push((library, modified));
            }
        }
    }
    stamps.sort_by(|a, b| a.0.cmp(&b.0));
    stamps
}

pub fn has_account(custom_path: Option<&Path>) -> bool {
    !account_stamps(custom_path).is_empty()
}

pub fn sign_out(custom_path: Option<&Path>) -> Result<(), String> {
    if cfg!(target_os = "linux") {
        let _ = inspector::sign_out();
    }
    for dir in profile_dirs(custom_path) {
        sign_out_in_profile(&dir)?;
    }
    Ok(())
}

fn sign_out_in_profile(dir: &Path) -> Result<(), String> {
    let auth_dir = dir.join("auth");
    if auth_dir.is_dir() {
        fs::remove_dir_all(&auth_dir)
            .map_err(|err| format!("Could not clear Epic v2 auth at {}: {err}", auth_dir.display()))?;
    }
    let accounts_dir = dir.join("cache/prod/account");
    if accounts_dir.is_dir() {
        fs::remove_dir_all(&accounts_dir).map_err(|err| {
            format!(
                "Could not clear Epic v2 account cache at {}: {err}",
                accounts_dir.display()
            )
        })?;
    }
    Ok(())
}

pub fn spawn_launcher(install: &LauncherInstall, extra_args: &[&str]) -> Result<Child, String> {
    spawn_launcher_with_env(install, extra_args, &[])
}

pub fn spawn_launcher_with_env(
    install: &LauncherInstall,
    extra_args: &[&str],
    extra_env: &[(&str, &str)],
) -> Result<Child, String> {
    let mut command = match install {
        LauncherInstall::Binary { path, .. } => {
            if in_flatpak() {
                let mut cmd = Command::new("/app/bin/host-command");
                let needs_env = needs_extract_and_run(path) || !extra_env.is_empty();
                if needs_env {
                    cmd.arg("env");
                    if needs_extract_and_run(path) {
                        cmd.arg("APPIMAGE_EXTRACT_AND_RUN=1");
                    }
                    for (k, v) in extra_env {
                        cmd.arg(format!("{k}={v}"));
                    }
                }
                cmd.arg(path);
                cmd
            } else {
                let mut cmd = Command::new(path);
                if needs_extract_and_run(path) {
                    cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
                }
                for (k, v) in extra_env {
                    cmd.env(k, v);
                }
                cmd
            }
        }
        LauncherInstall::Flatpak { app_id } => {
            if in_flatpak() {
                let mut cmd = Command::new("/app/bin/host-command");
                cmd.args(["flatpak", "run"]);
                for (k, v) in extra_env {
                    cmd.arg(format!("--env={k}={v}"));
                }
                cmd.arg(app_id);
                cmd
            } else {
                let mut cmd = Command::new("flatpak");
                cmd.arg("run");
                for (k, v) in extra_env {
                    cmd.arg(format!("--env={k}={v}"));
                }
                cmd.arg(app_id);
                cmd
            }
        }
        LauncherInstall::Desktop { program, args } => {
            let mut cmd = Command::new(program);
            cmd.args(args);
            for (k, v) in extra_env {
                cmd.env(k, v);
            }
            cmd
        }
    };
    command
        .args(extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
        if extra_args.iter().any(|arg| *arg == "--autostart") {
            command.show_window(0);
        }
    }
    command
        .spawn()
        .map_err(|err| format!("Could not start Epic Games Launcher v2: {err}"))
}

pub fn checkout_offer(
    custom_path: Option<&Path>,
    namespace: &str,
    offer_id: &str,
) -> Result<bool, String> {
    if cfg!(target_os = "linux") {
        return inspector::checkout_offer(custom_path, namespace, offer_id);
    }
    Err("In-app Epic Games v2 checkout popup is only supported on Linux.".into())
}

pub fn sign_in(custom_path: Option<&Path>) -> Result<bool, String> {
    if cfg!(target_os = "linux") {
        return inspector::browser_sign_in(custom_path);
    }
    let launcher = discover_launcher(custom_path).ok_or(
        "Epic Games Launcher v2 is not installed. Install it from Settings -> Providers.",
    )?;
    let before = account_stamps(custom_path);
    let already_running = downloads::live_api(custom_path).is_some();
    let mut child = if already_running {
        spawn_launcher(&launcher, &["com.epicgames.launcher://store/library"])?
    } else {
        spawn_launcher(&launcher, &[])?
    };
    let deadline = Instant::now() + Duration::from_secs(if already_running { 180 } else { 600 });
    while Instant::now() < deadline {
        let now = account_stamps(custom_path);
        let library_updated = now.iter().any(|(path, mtime)| {
            path.file_name().is_some_and(|n| n == "library-cache.json")
                && before
                    .iter()
                    .find(|(p, _)| p == path)
                    .is_none_or(|(_, old)| mtime > old)
        });
        if library_updated {
            thread::sleep(Duration::from_millis(1200));
            return Ok(true);
        }
        if already_running {
            if downloads::live_api(custom_path).is_none() {
                let final_stamps = account_stamps(custom_path);
                return Ok(final_stamps != before);
            }
            thread::sleep(Duration::from_millis(400));
            continue;
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                let final_stamps = account_stamps(custom_path);
                return Ok(final_stamps != before || !final_stamps.is_empty());
            }
            Ok(None) => thread::sleep(Duration::from_millis(400)),
            Err(_) => break,
        }
    }
    Ok(has_account(custom_path))
}

pub fn action_for_uri(uri: &str, custom_path: Option<&Path>) -> GameAction {
    if let Some(launcher) = discover_launcher(custom_path) {
        match launcher {
            LauncherInstall::Binary { path, .. } => {
                let program = path.to_string_lossy().into_owned();
                if in_flatpak() {
                    let mut args = Vec::new();
                    if needs_extract_and_run(&path) {
                        args.push("env".into());
                        args.push("APPIMAGE_EXTRACT_AND_RUN=1".into());
                    }
                    args.push(program);
                    args.push(uri.into());
                    return catalog::command("Epic v2", "/app/bin/host-command".into(), args);
                }
                let mut action = catalog::command("Epic v2", program, vec![uri.into()]);
                if needs_extract_and_run(&path)
                    && let crate::model::ActionTarget::Command { env, .. } = &mut action.target
                {
                    env.insert("APPIMAGE_EXTRACT_AND_RUN".into(), "1".into());
                }
                return action;
            }
            LauncherInstall::Flatpak { app_id } => {
                if in_flatpak() {
                    return catalog::command(
                        "Epic v2",
                        "/app/bin/host-command".into(),
                        vec!["flatpak".into(), "run".into(), app_id.into(), uri.into()],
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
    fn sign_out_in_profile_clears_auth_and_account_cache_only() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("auth")).unwrap();
        fs::create_dir_all(dir.path().join("cache/prod/account/abc")).unwrap();
        fs::write(dir.path().join("auth/token.json"), "{}").unwrap();
        fs::write(dir.path().join("cache/prod/account/abc/library-cache.json"), "{}").unwrap();
        fs::write(dir.path().join("installations.jsonl"), "installed-game\n").unwrap();

        sign_out_in_profile(dir.path()).unwrap();

        assert!(!dir.path().join("auth").exists());
        assert!(!dir.path().join("cache/prod/account").exists());
        assert!(dir.path().join("installations.jsonl").is_file());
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
