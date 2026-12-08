use crate::gog::tools::{COMET, download_pinned_bytes, sha256_bytes, sha256_file, write_atomic_bytes};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

pub const PORT: u16 = 9977;
pub const SERVICE_NAME: &str = "GalaxyCommunication";
pub const SERVICE_EXE: &str = r"C:\ProgramData\GOG.com\Galaxy\redists\GalaxyCommunication.exe";

const DUMMY_ASSET: &str = "dummy-service.zip";
const DUMMY_FILES: [&str; 2] = ["GalaxyCommunication.exe", "update-permissions.exe"];
const DUMMY_ZIP_SHA256: &str = "e89e837fb33d11e4757fe4ff46255ea35d95e1ed32750ef804a28bee8ef7de53";
const DUMMY_SHA256: [&str; 2] = [
    "9c834cfbc106bbab314c78ce3ca8b66807fa3e2f59efee62c2a5b0728ea8d1e3",
    "431d952ebb1d082dcf5dcb8b1db6e117d6bbf8ad0755fb4d448952c5edd45921",
];

const UPLOAD_GRACE: Duration = Duration::from_secs(12);
const WINE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, PartialEq, Eq)]
pub struct GalaxyLogin {
    pub access_token: String,
    pub refresh_token: String,
    pub user_id: String,
    pub username: String,
}

impl std::fmt::Debug for GalaxyLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GalaxyLogin")
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

pub fn comet_args(login: &GalaxyLogin) -> Vec<String> {
    vec![
        "--access-token".into(),
        login.access_token.clone(),
        "--refresh-token".into(),
        login.refresh_token.clone(),
        "--user-id".into(),
        login.user_id.clone(),
        "--username".into(),
        login.username.clone(),
    ]
}

pub fn redacted_log_line(bin: &Path, login: &GalaxyLogin) -> String {
    format!(
        "{} --access-token <hidden> --refresh-token <hidden> --user-id {} --username {}",
        bin.display(),
        login.user_id,
        login.username
    )
}

pub fn port_taken() -> bool {
    TcpListener::bind(("127.0.0.1", PORT)).is_err()
}

pub fn wait_for_port(limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if !port_taken() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn dummy_service_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tools/comet/dummy-service")
}

pub fn ensure_dummy_service(data_dir: &Path) -> Result<PathBuf, String> {
    ensure_dummy_service_pinned(data_dir, DUMMY_ZIP_SHA256, &DUMMY_SHA256)
}

fn ensure_dummy_service_pinned(
    data_dir: &Path,
    zip_pin: &str,
    file_pins: &[&str; 2],
) -> Result<PathBuf, String> {
    static BUSY: Mutex<()> = Mutex::new(());
    let _guard = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let dir = dummy_service_dir(data_dir);
    let already_valid = DUMMY_FILES
        .iter()
        .zip(file_pins)
        .all(|(name, pin)| sha256_file(&dir.join(name)).is_ok_and(|sum| sum == *pin));
    if already_valid {
        return Ok(dir);
    }
    if crate::http::network_disabled() {
        return Err("Comet dummy service is not installed and network access is disabled".into());
    }
    let url = COMET.download_url(DUMMY_ASSET);
    let bytes = download_pinned_bytes(&url, zip_pin, 16 * 1024 * 1024)?;
    extract_dummy_service(&bytes, &dir, file_pins)?;
    Ok(dir)
}

pub(crate) fn extract_dummy_service(
    zip_bytes: &[u8],
    dest_dir: &Path,
    file_pins: &[&str; 2],
) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| e.to_string())?;
    let mut extracted = Vec::with_capacity(DUMMY_FILES.len());
    for (name, pin) in DUMMY_FILES.iter().zip(file_pins) {
        let entry = archive
            .by_name(name)
            .map_err(|e| format!("{name} missing in {DUMMY_ASSET}: {e}"))?;
        let mut bytes = Vec::new();
        entry
            .take(8 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("reading {name}: {e}"))?;
        let sum = sha256_bytes(&bytes);
        if sum != *pin {
            return Err(format!("{name} in {DUMMY_ASSET} failed SHA-256 verification"));
        }
        extracted.push((*name, bytes));
    }
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    for (name, bytes) in extracted {
        write_atomic_bytes(&dest_dir.join(name), &bytes, false)?;
    }
    Ok(())
}

pub fn prefix_root(prefix: &Path) -> Option<PathBuf> {
    if prefix.as_os_str().is_empty() {
        return None;
    }
    [prefix.join("pfx"), prefix.to_path_buf()]
        .into_iter()
        .find(|p| p.join("drive_c").is_dir())
}

pub fn service_in_prefix(root: &Path) -> PathBuf {
    root.join("drive_c/ProgramData/GOG.com/Galaxy/redists/GalaxyCommunication.exe")
}

pub fn setup_wine_prefix_service(
    prefix: &Path,
    wine_program: &str,
    wine_prefix_args: &[String],
    wine_env: &BTreeMap<String, String>,
    dummy_dir: &Path,
) -> Result<bool, String> {
    let Some(root) = prefix_root(prefix) else {
        return Ok(false);
    };
    let target = service_in_prefix(&root);
    if target.is_file() {
        return Ok(false);
    }
    let source = dummy_dir.join(DUMMY_FILES[0]);
    if !source.is_file() {
        return Err(format!("Missing {}", source.display()));
    }
    let binpath = format!("binpath={SERVICE_EXE}");
    let sc_args = ["sc", "create", SERVICE_NAME, &binpath];
    let reg_args = [
        "reg",
        "add",
        r"HKLM\SOFTWARE\WOW6432Node\GOG.com\GalaxyClient\paths",
        "/v",
        "client",
        "/t",
        "REG_SZ",
        "/d",
        r"C:\Program Files\GOG Galaxy",
        "/f",
    ];
    let _ = run_wine_helper(wine_program, wine_prefix_args, &sc_args, wine_env, WINE_TIMEOUT);
    let reg_ok = run_wine_helper(wine_program, wine_prefix_args, &reg_args, wine_env, WINE_TIMEOUT)?;
    if !reg_ok {
        return Err("Failed to register GOG Galaxy paths in Wine prefix".into());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(&source, &target)
        .map_err(|e| format!("Could not copy GalaxyCommunication.exe: {e}"))?;
    Ok(true)
}

fn run_wine_helper(
    program: &str,
    prefix_args: &[String],
    inner_args: &[&str],
    env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<bool, String> {
    let mut cmd = Command::new(program);
    cmd.args(prefix_args)
        .args(inner_args)
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not run {program}: {e}"))?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(status.success());
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn comet_data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("comet"));
    }
    if cfg!(target_os = "linux") {
        return match std::env::var_os("XDG_DATA_HOME") {
            Some(d) => Some(PathBuf::from(d).join("comet")),
            None => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/comet")),
        };
    }
    None
}

pub fn gameplay_db(data_dir: &Path, client_id: &str, user_id: &str) -> PathBuf {
    data_dir
        .join("gameplay")
        .join(client_id)
        .join(user_id)
        .join("gameplay.db")
}

struct RunningComet {
    child: Child,
    games: HashSet<String>,
}

#[derive(Default)]
pub struct CometManager {
    state: Mutex<Option<RunningComet>>,
}

impl CometManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ensure_for_game(
        &self,
        data_dir: &Path,
        game_key: &str,
        login: &GalaxyLogin,
        custom_comet: Option<&Path>,
    ) -> Result<bool, String> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(running) = guard.as_mut() {
            if matches!(running.child.try_wait(), Ok(None)) {
                running.games.insert(game_key.to_owned());
                return Ok(true);
            }
            *guard = None;
        }
        drop(guard);

        if port_taken() {
            return Ok(false);
        }

        let bin = COMET.ensure(data_dir, custom_comet)?;
        let log_file = data_dir.join("logs/comet.log");
        if let Some(parent) = log_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&log_file, format!("Launching: {}\n\n", redacted_log_line(&bin, login)));
        let log_out = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_file)
            .ok();
        let log_err = log_out.as_ref().and_then(|f| f.try_clone().ok());

        let mut cmd = Command::new(&bin);
        cmd.args(comet_args(login)).stdin(Stdio::null());
        if let Some(out) = log_out {
            cmd.stdout(out);
        } else {
            cmd.stdout(Stdio::null());
        }
        if let Some(err) = log_err {
            cmd.stderr(err);
        } else {
            cmd.stderr(Stdio::null());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(running) = guard.as_mut()
            && matches!(running.child.try_wait(), Ok(None))
        {
            running.games.insert(game_key.to_owned());
            return Ok(true);
        }
        if port_taken() {
            return Ok(false);
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("Could not start Comet ({}): {e}", bin.display()))?;
        let mut games = HashSet::new();
        games.insert(game_key.to_owned());
        *guard = Some(RunningComet { child, games });
        Ok(true)
    }

    pub fn release_game(&self, game_key: &str) {
        let to_stop = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(running) = guard.as_mut() else {
                return;
            };
            running.games.remove(game_key);
            if running.games.is_empty() {
                guard.take().map(|r| r.child)
            } else {
                None
            }
        };
        if let Some(child) = to_stop {
            std::thread::spawn(move || stop_gracefully(child));
        }
    }

    pub fn sync_active_games(&self, running_keys: &HashSet<String>) {
        let to_stop = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(running) = guard.as_mut() else {
                return;
            };
            running.games.retain(|k| running_keys.contains(k));
            if running.games.is_empty() {
                guard.take().map(|r| r.child)
            } else {
                None
            }
        };
        if let Some(child) = to_stop {
            std::thread::spawn(move || stop_gracefully(child));
        }
    }

    pub fn stop_all(&self) {
        let child = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .map(|r| r.child);
        if let Some(child) = child {
            stop_gracefully(child);
        }
    }

    pub fn is_running(&self) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let alive = guard
            .as_mut()
            .is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
        if !alive {
            *guard = None;
        }
        alive
    }
}

fn stop_gracefully(mut child: Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }
    #[cfg(not(unix))]
    let _ = child.kill();

    let deadline = Instant::now() + UPLOAD_GRACE;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_login() -> GalaxyLogin {
        GalaxyLogin {
            access_token: "acc-secret".into(),
            refresh_token: "ref-secret".into(),
            user_id: "4242".into(),
            username: "player".into(),
        }
    }

    #[test]
    fn comet_args_and_redacted_logging_never_leak_tokens() {
        let login = sample_login();
        assert_eq!(
            comet_args(&login),
            [
                "--access-token",
                "acc-secret",
                "--refresh-token",
                "ref-secret",
                "--user-id",
                "4242",
                "--username",
                "player"
            ]
        );
        let line = redacted_log_line(Path::new("/tools/comet"), &login);
        assert!(!line.contains("acc-secret") && !line.contains("ref-secret"));
        assert!(line.contains("4242") && line.contains("player"));
        let dbg = format!("{login:?}");
        assert!(!dbg.contains("acc-secret") && !dbg.contains("ref-secret"));
    }

    #[test]
    fn dummy_service_archive_verifies_sha256_and_extracts() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut cursor);
            for f in DUMMY_FILES {
                w.start_file(f, zip::write::SimpleFileOptions::default())
                    .unwrap();
                w.write_all(f.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let zip_bytes = cursor.into_inner();
        let pins = DUMMY_FILES.map(|f| sha256_bytes(f.as_bytes()));
        let bad = extract_dummy_service(&zip_bytes, dir.path(), &[pins[0].as_str(), "0000"]);
        assert!(bad.is_err());
        assert!(!dir.path().join(DUMMY_FILES[0]).exists());

        extract_dummy_service(&zip_bytes, dir.path(), &[pins[0].as_str(), pins[1].as_str()])
            .unwrap();
        assert_eq!(
            fs::read(dir.path().join("GalaxyCommunication.exe")).unwrap(),
            b"GalaxyCommunication.exe"
        );
    }

    #[test]
    fn prefix_root_and_gameplay_db_paths_follow_wine_and_comet_layout() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(prefix_root(dir.path()), None);
        fs::create_dir_all(dir.path().join("pfx/drive_c")).unwrap();
        assert_eq!(prefix_root(dir.path()), Some(dir.path().join("pfx")));
        assert_eq!(
            service_in_prefix(&dir.path().join("pfx")),
            dir.path()
                .join("pfx/drive_c/ProgramData/GOG.com/Galaxy/redists/GalaxyCommunication.exe")
        );
        assert_eq!(
            gameplay_db(Path::new("/data/comet"), "5007", "4242"),
            PathBuf::from("/data/comet/gameplay/5007/4242/gameplay.db")
        );
    }

    #[cfg(unix)]
    #[test]
    fn wine_prefix_service_setup_runs_sc_and_reg_and_copies_exe() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join("prefix");
        fs::create_dir_all(prefix.join("drive_c")).unwrap();
        let dummy = dir.path().join("dummy");
        fs::create_dir_all(&dummy).unwrap();
        fs::write(dummy.join("GalaxyCommunication.exe"), b"MZ-dummy").unwrap();
        let log = dir.path().join("wine.log");
        let fake_wine = dir.path().join("fake-wine");
        fs::write(
            &fake_wine,
            format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 0\n", log.display()),
        )
        .unwrap();
        fs::set_permissions(&fake_wine, fs::Permissions::from_mode(0o755)).unwrap();

        let ran = setup_wine_prefix_service(
            &prefix,
            &fake_wine.to_string_lossy(),
            &[],
            &BTreeMap::new(),
            &dummy,
        )
        .unwrap();
        assert!(ran);
        assert_eq!(
            fs::read(service_in_prefix(&prefix)).unwrap(),
            b"MZ-dummy"
        );
        let calls = fs::read_to_string(&log).unwrap();
        assert!(calls.contains("sc create GalaxyCommunication"));
        assert!(calls.contains("GalaxyClient\\paths"));

        let second = setup_wine_prefix_service(
            &prefix,
            &fake_wine.to_string_lossy(),
            &[],
            &BTreeMap::new(),
            &dummy,
        )
        .unwrap();
        assert!(!second);
    }
}
