pub mod periodic;

use crate::{
    discovery, http,
    model::{LibraryGame, Os, Report},
    platform, storage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const ENV_BIN: &str = "RAESIR_LUDUSAVI_BIN";
pub const SETTINGS_FILE: &str = "saves.json";
pub const HISTORY_FILE: &str = "saves-history.json";
const GITHUB_LATEST_API: &str = "https://api.github.com/repos/mtkennerly/ludusavi/releases/latest";
const MIN_INTERVAL_MINUTES: u32 = 5;
const MAX_INTERVAL_MINUTES: u32 = 1440;

static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub struct InFlight;

impl InFlight {
    pub fn acquire() -> Option<Self> {
        IN_FLIGHT
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveFormat {
    #[default]
    Zip,
    Simple,
}

impl SaveFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Simple => "simple",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveCompression {
    None,
    #[default]
    Deflate,
    Bzip2,
    Zstd,
}

impl SaveCompression {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Deflate => "deflate",
            Self::Bzip2 => "bzip2",
            Self::Zstd => "zstd",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    #[serde(default)]
    pub format: SaveFormat,
    #[serde(default)]
    pub compression: SaveCompression,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_limit: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub differential_limit: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<String>,
    #[serde(default)]
    pub use_installed_config: bool,
}

impl Default for SaveSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: None,
            backup_path: None,
            format: SaveFormat::Zip,
            compression: SaveCompression::Deflate,
            full_limit: Some(5),
            differential_limit: Some(5),
            binary_path: None,
            use_installed_config: false,
        }
    }
}

impl SaveSettings {
    pub fn normalized(mut self) -> Self {
        self.interval_minutes = self
            .interval_minutes
            .filter(|&m| m > 0)
            .map(|m| m.clamp(MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES));
        self.full_limit = self.full_limit.filter(|&n| n >= 1);
        self.backup_path = self
            .backup_path
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.binary_path = self
            .binary_path
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self
    }

    pub fn effective_backup_dir(&self, data_dir: &Path) -> PathBuf {
        self.backup_path
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| default_backup_dir(data_dir))
    }

    pub fn periodic_interval(&self) -> Option<Duration> {
        self.enabled
            .then_some(self.interval_minutes)
            .flatten()
            .filter(|&m| m > 0)
            .map(|m| Duration::from_secs(u64::from(m.clamp(MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES)) * 60))
    }
}

pub fn default_backup_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("save-backups")
}

pub fn managed_binary_path(data_dir: &Path) -> PathBuf {
    data_dir
        .join("tools")
        .join("bin")
        .join(format!("ludusavi{}", env::consts::EXE_SUFFIX))
}

pub fn load_settings(data_dir: &Path) -> SaveSettings {
    let path = data_dir.join(SETTINGS_FILE);
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<SaveSettings>(&text).ok())
        .map(SaveSettings::normalized)
        .unwrap_or_default()
}

pub fn save_settings(data_dir: &Path, settings: &SaveSettings) -> Result<(), String> {
    let normalized = settings.clone().normalized();
    storage::write_json(&data_dir.join(SETTINGS_FILE), &normalized)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastBackupRecord {
    pub game_name: String,
    pub backed_up_at: String,
    pub total_files: usize,
    pub total_bytes: u64,
    pub backup_path: String,
}

pub fn load_history(data_dir: &Path) -> BTreeMap<String, LastBackupRecord> {
    let path = data_dir.join(HISTORY_FILE);
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn record_history(
    data_dir: &Path,
    game_key: &str,
    record: LastBackupRecord,
) -> Result<(), String> {
    let mut map = load_history(data_dir);
    map.insert(game_key.to_owned(), record);
    storage::write_json(&data_dir.join(HISTORY_FILE), &map)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LudusaviStatus {
    pub binary: Option<PathBuf>,
    pub managed: bool,
    pub version: Option<String>,
    pub backup_dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSnapshot {
    pub name: String,
    pub when: String,
    pub os: Option<String>,
    pub comment: Option<String>,
    pub locked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupResult {
    pub game_name: String,
    pub ran: bool,
    pub skipped_reason: Option<String>,
    pub total_games: u64,
    pub total_files: usize,
    pub total_bytes: u64,
    pub backup_path: PathBuf,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreResult {
    pub game_name: String,
    pub backup_name: Option<String>,
    pub restored_files: usize,
    pub restored_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct CommandOutput {
    pub status_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.status_code == Some(0)
    }
}

pub trait Runner: Send + Sync {
    fn run(&self, binary: &Path, args: &[String]) -> Result<CommandOutput, String>;
}

pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, binary: &Path, args: &[String]) -> Result<CommandOutput, String> {
        let mut cmd = Command::new(binary);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let output = cmd
            .output()
            .map_err(|e| format!("Could not run Ludusavi ({}): {e}", binary.display()))?;
        Ok(CommandOutput {
            status_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

pub fn find_binary(data_dir: &Path, preferred: Option<&str>) -> Option<PathBuf> {
    if let Some(env_path) = env::var_os(ENV_BIN).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(env_path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(custom) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(custom);
        if path.is_file() {
            return Some(path);
        }
    }
    let managed = managed_binary_path(data_dir);
    if managed.is_file() {
        return Some(managed);
    }
    if let Some(on_path) = discovery::program("ludusavi") {
        return Some(PathBuf::from(on_path));
    }
    let mut candidates = Vec::new();
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/usr/bin/ludusavi"));
        candidates.push(PathBuf::from("/usr/local/bin/ludusavi"));
        if let Some(home) = platform::home() {
            candidates.push(home.join(".local/bin/ludusavi"));
        }
    }
    #[cfg(windows)]
    {
        let local = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| platform::home().map(|h| h.join("AppData").join("Local")));
        if let Some(local) = local {
            candidates.push(local.join("Programs").join("Ludusavi").join("ludusavi.exe"));
            candidates.push(
                local
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links")
                    .join("ludusavi.exe"),
            );
        }
        if let Some(pf) = env::var_os("ProgramFiles").map(PathBuf::from) {
            candidates.push(pf.join("Ludusavi").join("ludusavi.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn status(data_dir: &Path, settings: &SaveSettings) -> LudusaviStatus {
    let managed_path = managed_binary_path(data_dir);
    let binary = find_binary(data_dir, settings.binary_path.as_deref());
    let managed = binary.as_ref().is_some_and(|b| b == &managed_path);
    let version = binary.as_ref().and_then(|bin| {
        SystemRunner
            .run(bin, &["--version".to_owned()])
            .ok()
            .filter(|out| out.success())
            .map(|out| out.stdout.trim().to_owned())
            .filter(|s| !s.is_empty())
    });
    LudusaviStatus {
        binary,
        managed,
        version,
        backup_dir: settings.effective_backup_dir(data_dir),
    }
}

pub fn select_release_asset(release_json: &Value, os: &str, arch: &str) -> Option<(String, String)> {
    let assets = release_json.get("assets")?.as_array()?;
    let suffix = match (os, arch) {
        ("linux", "x86_64") => "-linux.tar.gz",
        ("windows", "x86_64") => "-win64.zip",
        ("macos", _) => "-mac.tar.gz",
        _ => return None,
    };
    assets.iter().find_map(|asset| {
        let name = asset.get("name")?.as_str()?;
        let url = asset.get("browser_download_url")?.as_str()?;
        (name.starts_with("ludusavi-") && name.ends_with(suffix))
            .then(|| (name.to_owned(), url.to_owned()))
    })
}

pub fn ensure_binary(data_dir: &Path, preferred: Option<&str>) -> Result<PathBuf, String> {
    if let Some(found) = find_binary(data_dir, preferred) {
        return Ok(found);
    }
    if http::network_disabled() {
        return Err("Ludusavi is not installed and network downloads are disabled.".into());
    }
    let client = http::https_only()?;
    let release: Value = client
        .get(GITHUB_LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not check Ludusavi releases: {e}"))?
        .json()
        .map_err(|e| format!("Could not parse Ludusavi release info: {e}"))?;
    let (asset_name, url) = select_release_asset(&release, env::consts::OS, env::consts::ARCH)
        .ok_or_else(|| {
            format!(
                "No Ludusavi release binary is available for {} {}",
                env::consts::OS,
                env::consts::ARCH
            )
        })?;
    let target = managed_binary_path(data_dir);
    let bin_dir = target
        .parent()
        .ok_or("Ludusavi target path has no parent directory")?;
    fs::create_dir_all(bin_dir).map_err(|e| format!("Could not create {}: {e}", bin_dir.display()))?;
    let archive_path = bin_dir.join(format!("{asset_name}.partial"));
    let download_result = (|| -> Result<(), String> {
        let mut resp = client
            .get(&url)
            .timeout(Duration::from_secs(180))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("Could not download Ludusavi: {e}"))?;
        let mut file = fs::File::create(&archive_path)
            .map_err(|e| format!("Could not create {}: {e}", archive_path.display()))?;
        std::io::copy(&mut resp, &mut file)
            .map_err(|e| format!("Could not write Ludusavi archive: {e}"))?;
        file.sync_all().map_err(|e| e.to_string())?;
        extract_ludusavi_binary(&archive_path, &asset_name, &target)
    })();
    let _ = fs::remove_file(&archive_path);
    download_result?;
    Ok(target)
}

fn extract_ludusavi_binary(archive_path: &Path, asset_name: &str, target: &Path) -> Result<(), String> {
    let exe_name = format!("ludusavi{}", env::consts::EXE_SUFFIX);
    let mut binary_bytes = Vec::new();
    if asset_name.ends_with(".zip") {
        let file = fs::File::open(archive_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let mut found = false;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let is_match = entry
                .name()
                .ok()
                .and_then(|name| {
                    Path::new(name.as_ref())
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.eq_ignore_ascii_case(&exe_name))
                })
                .unwrap_or(false);
            if is_match {
                entry
                    .read_to_end(&mut binary_bytes)
                    .map_err(|e| e.to_string())?;
                found = true;
                break;
            }
        }
        if !found {
            return Err(format!("Could not find {exe_name} inside {asset_name}"));
        }
    } else {
        #[cfg(target_os = "linux")]
        {
            let file = fs::File::open(archive_path).map_err(|e| e.to_string())?;
            let gz = flate2::read::GzDecoder::new(file);
            let mut archive = tar::Archive::new(gz);
            let mut found = false;
            for entry in archive.entries().map_err(|e| e.to_string())? {
                let mut entry = entry.map_err(|e| e.to_string())?;
                let is_match = entry
                    .path()
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_os_string()))
                    .is_some_and(|n| n == exe_name.as_str());
                if is_match {
                    entry
                        .read_to_end(&mut binary_bytes)
                        .map_err(|e| e.to_string())?;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(format!("Could not find {exe_name} inside {asset_name}"));
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            return Err(format!("Unsupported archive format: {asset_name}"));
        }
    }
    let parent = target.parent().ok_or("Missing target parent")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(&binary_bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    temp.persist(target)
        .map_err(|e| format!("Could not install Ludusavi binary: {e}"))?;
    Ok(())
}

pub fn wine_prefix_for_game(game: &LibraryGame, report: Option<&Report>) -> Option<PathBuf> {
    if Os::host() != Os::Linux {
        return None;
    }
    if game.store == "steam"
        && let Ok(appid) = game.id.parse::<u32>()
    {
        for install in &game.installations {
            if install.os != Os::Linux || install.library.is_empty() {
                continue;
            }
            let compat = Path::new(&install.library)
                .join("compatdata")
                .join(appid.to_string());
            if let Some(pfx) = resolve_wine_prefix(&compat) {
                return Some(pfx);
            }
        }
        if let Some(report) = report {
            for lib in &report.libraries {
                if lib.os != Os::Linux {
                    continue;
                }
                let compat = Path::new(&lib.path)
                    .join("compatdata")
                    .join(appid.to_string());
                if let Some(pfx) = resolve_wine_prefix(&compat) {
                    return Some(pfx);
                }
            }
        }
    }
    if let Some(report) = report {
        let local_paths: Vec<&Path> = game
            .installations
            .iter()
            .filter(|i| i.os == Os::Linux && !i.path.is_empty())
            .map(|i| Path::new(&i.path))
            .collect();
        for prefix in discovery::prefixes(report) {
            if !prefix.local {
                continue;
            }
            if local_paths.iter().any(|p| p.starts_with(&prefix.path)) {
                return resolve_wine_prefix(&prefix.path);
            }
        }
    }
    None
}

pub fn resolve_wine_prefix(candidate: &Path) -> Option<PathBuf> {
    if candidate.join("drive_c").is_dir() {
        return Some(candidate.to_path_buf());
    }
    let pfx = candidate.join("pfx");
    pfx.join("drive_c").is_dir().then_some(pfx)
}

pub fn find_commands(game: &LibraryGame) -> Vec<Vec<String>> {
    let mut cmds = Vec::new();
    if game.store == "steam" && !game.id.is_empty() && game.id.chars().all(|c| c.is_ascii_digit()) {
        cmds.push(vec![
            "find".into(),
            "--api".into(),
            "--steam-id".into(),
            game.id.clone(),
        ]);
    }
    if game.store == "gog" && !game.id.is_empty() && game.id.chars().all(|c| c.is_ascii_digit()) {
        cmds.push(vec![
            "find".into(),
            "--api".into(),
            "--gog-id".into(),
            game.id.clone(),
        ]);
    }
    if !game.title.trim().is_empty() {
        cmds.push(vec!["find".into(), "--api".into(), game.title.clone()]);
    }
    cmds
}

pub fn backup_command(
    settings: &SaveSettings,
    backup_dir: &Path,
    wine_prefix: Option<&Path>,
    game_name: &str,
) -> Vec<String> {
    let mut args = vec![
        "backup".to_owned(),
        "--force".to_owned(),
        "--api".to_owned(),
        "--no-cloud-sync".to_owned(),
    ];
    if !settings.use_installed_config {
        args.push("--path".into());
        args.push(backup_dir.to_string_lossy().into_owned());
        args.push("--format".into());
        args.push(settings.format.as_str().into());
        if settings.format == SaveFormat::Zip {
            args.push("--compression".into());
            args.push(settings.compression.as_str().into());
        }
    }
    if let Some(prefix) = wine_prefix {
        args.push("--wine-prefix".into());
        args.push(prefix.to_string_lossy().into_owned());
    }
    if let Some(full) = settings.full_limit {
        args.push("--full-limit".into());
        args.push(full.max(1).to_string());
    }
    if let Some(diff) = settings.differential_limit {
        args.push("--differential-limit".into());
        args.push(diff.to_string());
    }
    args.push(game_name.to_owned());
    args
}

pub fn list_backups_command(
    settings: &SaveSettings,
    backup_dir: &Path,
    game_name: &str,
) -> Vec<String> {
    let mut args = vec!["backups".to_owned(), "--api".to_owned()];
    if !settings.use_installed_config {
        args.push("--path".into());
        args.push(backup_dir.to_string_lossy().into_owned());
    }
    args.push(game_name.to_owned());
    args
}

pub fn restore_command(
    settings: &SaveSettings,
    backup_dir: &Path,
    game_name: &str,
    snapshot_name: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "restore".to_owned(),
        "--force".to_owned(),
        "--api".to_owned(),
    ];
    if !settings.use_installed_config {
        args.push("--path".into());
        args.push(backup_dir.to_string_lossy().into_owned());
    }
    if let Some(snap) = snapshot_name.filter(|s| !s.is_empty()) {
        args.push("--backup".into());
        args.push(snap.to_owned());
    }
    args.push(game_name.to_owned());
    args
}

pub fn parse_json(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Value::Object(Default::default());
    }
    serde_json::from_str(trimmed).unwrap_or_else(|_| Value::Object(Default::default()))
}

pub fn best_find_match(payload: &Value) -> Option<String> {
    let games = payload.get("games")?.as_object()?;
    let mut best: Option<(&String, f64)> = None;
    for (name, info) in games {
        let score = info.get("score").and_then(Value::as_f64).unwrap_or(0.0);
        if best.is_none_or(|(_, b)| score > b) {
            best = Some((name, score));
        }
    }
    best.map(|(name, _)| name.clone())
}

pub fn parse_snapshots(payload: &Value, game_name: &str) -> Vec<SaveSnapshot> {
    let Some(games) = payload.get("games").and_then(Value::as_object) else {
        return Vec::new();
    };
    let entry = games
        .get(game_name)
        .or_else(|| games.values().next());
    let Some(backups) = entry
        .and_then(|g| g.get("backups"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out: Vec<SaveSnapshot> = backups
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.to_owned();
            let when = item
                .get("when")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let os = item.get("os").and_then(Value::as_str).map(str::to_owned);
            let comment = item
                .get("comment")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let locked = item.get("locked").and_then(Value::as_bool).unwrap_or(false);
            Some(SaveSnapshot {
                name,
                when,
                os,
                comment,
                locked,
            })
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

pub fn resolve_game_name(runner: &dyn Runner, binary: &Path, game: &LibraryGame) -> String {
    for cmd in find_commands(game) {
        if let Ok(out) = runner.run(binary, &cmd)
            && out.success()
            && let Some(matched) = best_find_match(&parse_json(&out.stdout))
        {
            return matched;
        }
    }
    game.title.clone()
}

pub fn backup_game_with(
    runner: &dyn Runner,
    binary: &Path,
    data_dir: &Path,
    settings: &SaveSettings,
    game: &LibraryGame,
    report: Option<&Report>,
) -> BackupResult {
    let backup_dir = settings.effective_backup_dir(data_dir);
    let Some(_guard) = InFlight::acquire() else {
        return BackupResult {
            game_name: game.title.clone(),
            ran: false,
            skipped_reason: Some("Another save backup is already running.".into()),
            backup_path: backup_dir,
            ..Default::default()
        };
    };
    if !settings.use_installed_config
        && let Err(e) = fs::create_dir_all(&backup_dir)
    {
        return BackupResult {
            game_name: game.title.clone(),
            backup_path: backup_dir,
            error: Some(format!("Could not create save backup folder: {e}")),
            ..Default::default()
        };
    }
    let resolved_name = resolve_game_name(runner, binary, game);
    let wine_prefix = wine_prefix_for_game(game, report);
    let args = backup_command(settings, &backup_dir, wine_prefix.as_deref(), &resolved_name);
    let output = match runner.run(binary, &args) {
        Ok(out) => out,
        Err(e) => {
            return BackupResult {
                game_name: resolved_name,
                backup_path: backup_dir,
                error: Some(e),
                ..Default::default()
            };
        }
    };
    let payload = parse_json(&output.stdout);
    let total_games = payload
        .pointer("/overall/totalGames")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_files = payload
        .pointer("/overall/processedFiles")
        .or_else(|| payload.pointer("/overall/totalFiles"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let total_bytes = payload
        .pointer("/overall/processedBytes")
        .or_else(|| payload.pointer("/overall/totalBytes"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if !output.success() {
        let msg = output.stderr.trim();
        let err = if msg.is_empty() {
            format!("Ludusavi backup exited with {:?}", output.status_code)
        } else {
            msg.to_owned()
        };
        return BackupResult {
            game_name: resolved_name,
            total_games,
            total_files,
            total_bytes,
            backup_path: backup_dir,
            error: Some(err),
            ..Default::default()
        };
    }
    if total_games > 0 {
        let _ = record_history(
            data_dir,
            &game.key,
            LastBackupRecord {
                game_name: resolved_name.clone(),
                backed_up_at: chrono::Utc::now()
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                total_files,
                total_bytes,
                backup_path: backup_dir.to_string_lossy().into_owned(),
            },
        );
    }
    BackupResult {
        game_name: resolved_name,
        ran: true,
        skipped_reason: (total_games == 0).then(|| "No save files found by Ludusavi.".into()),
        total_games,
        total_files,
        total_bytes,
        backup_path: backup_dir,
        error: None,
    }
}

pub fn list_snapshots_with(
    runner: &dyn Runner,
    binary: &Path,
    data_dir: &Path,
    settings: &SaveSettings,
    game: &LibraryGame,
) -> Result<(String, Vec<SaveSnapshot>), String> {
    let backup_dir = settings.effective_backup_dir(data_dir);
    let game_name = load_history(data_dir)
        .get(&game.key)
        .map(|h| h.game_name.clone())
        .unwrap_or_else(|| resolve_game_name(runner, binary, game));
    let args = list_backups_command(settings, &backup_dir, &game_name);
    let output = runner.run(binary, &args)?;
    if !output.success() {
        let msg = output.stderr.trim();
        if msg.is_empty() {
            return Ok((game_name, Vec::new()));
        }
        return Err(msg.to_owned());
    }
    let payload = parse_json(&output.stdout);
    Ok((game_name.clone(), parse_snapshots(&payload, &game_name)))
}

pub fn restore_snapshot_with(
    runner: &dyn Runner,
    binary: &Path,
    data_dir: &Path,
    settings: &SaveSettings,
    game_name: &str,
    snapshot_name: Option<&str>,
) -> Result<RestoreResult, String> {
    let Some(_guard) = InFlight::acquire() else {
        return Err("Another save backup or restore is already running.".into());
    };
    let backup_dir = settings.effective_backup_dir(data_dir);
    let args = restore_command(settings, &backup_dir, game_name, snapshot_name);
    let output = runner.run(binary, &args)?;
    if !output.success() {
        let msg = output.stderr.trim();
        return Err(if msg.is_empty() {
            format!("Ludusavi restore exited with {:?}", output.status_code)
        } else {
            msg.to_owned()
        });
    }
    let payload = parse_json(&output.stdout);
    let restored_files = payload
        .pointer("/overall/processedFiles")
        .or_else(|| payload.pointer("/overall/totalFiles"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let restored_bytes = payload
        .pointer("/overall/processedBytes")
        .or_else(|| payload.pointer("/overall/totalBytes"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(RestoreResult {
        game_name: game_name.to_owned(),
        backup_name: snapshot_name.map(str::to_owned),
        restored_files,
        restored_bytes,
    })
}

pub fn backup_game(
    data_dir: &Path,
    game: &LibraryGame,
    report: Option<&Report>,
    download_if_missing: bool,
) -> BackupResult {
    let settings = load_settings(data_dir);
    let binary = if download_if_missing {
        ensure_binary(data_dir, settings.binary_path.as_deref())
    } else {
        find_binary(data_dir, settings.binary_path.as_deref())
            .ok_or_else(|| "Ludusavi is not installed.".to_owned())
    };
    match binary {
        Ok(bin) => backup_game_with(&SystemRunner, &bin, data_dir, &settings, game, report),
        Err(error) => BackupResult {
            game_name: game.title.clone(),
            backup_path: settings.effective_backup_dir(data_dir),
            error: Some(error),
            ..Default::default()
        },
    }
}

pub fn list_snapshots(
    data_dir: &Path,
    game: &LibraryGame,
) -> Result<(String, Vec<SaveSnapshot>), String> {
    let settings = load_settings(data_dir);
    let bin = find_binary(data_dir, settings.binary_path.as_deref())
        .ok_or_else(|| "Ludusavi is not installed yet.".to_owned())?;
    list_snapshots_with(&SystemRunner, &bin, data_dir, &settings, game)
}

pub fn restore_snapshot(
    data_dir: &Path,
    game_name: &str,
    snapshot_name: Option<&str>,
) -> Result<RestoreResult, String> {
    let settings = load_settings(data_dir);
    let bin = ensure_binary(data_dir, settings.binary_path.as_deref())?;
    restore_snapshot_with(&SystemRunner, &bin, data_dir, &settings, game_name, snapshot_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRunner {
        replies: Vec<(String, CommandOutput)>,
        calls: Mutex<Vec<Vec<String>>>,
    }

    impl FakeRunner {
        fn new(replies: Vec<(&str, &str, i32)>) -> Self {
            Self {
                replies: replies
                    .into_iter()
                    .map(|(cmd, out, code)| {
                        (
                            cmd.to_owned(),
                            CommandOutput {
                                status_code: Some(code),
                                stdout: out.to_owned(),
                                stderr: String::new(),
                            },
                        )
                    })
                    .collect(),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl Runner for FakeRunner {
        fn run(&self, _binary: &Path, args: &[String]) -> Result<CommandOutput, String> {
            self.calls.lock().unwrap().push(args.to_vec());
            let sub = args.first().map(String::as_str).unwrap_or("");
            if let Some((_, out)) = self.replies.iter().find(|(k, _)| k == sub) {
                return Ok(out.clone());
            }
            Ok(CommandOutput {
                status_code: Some(0),
                stdout: "{}".into(),
                stderr: String::new(),
            })
        }
    }

    #[test]
    fn settings_clamp_interval_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let settings = SaveSettings {
            enabled: true,
            interval_minutes: Some(1),
            full_limit: Some(0),
            ..Default::default()
        };
        save_settings(dir.path(), &settings).unwrap();
        let loaded = load_settings(dir.path());
        assert!(loaded.enabled);
        assert_eq!(loaded.interval_minutes, Some(5));
        assert_eq!(loaded.periodic_interval(), Some(Duration::from_secs(300)));
        assert_eq!(loaded.full_limit, None);

        let too_high = SaveSettings {
            enabled: true,
            interval_minutes: Some(99999),
            ..Default::default()
        }
        .normalized();
        assert_eq!(too_high.interval_minutes, Some(1440));
    }

    #[test]
    fn command_builders_and_find_match_work_correctly() {
        let game = crate::catalog::entry("steam", "1245620", "ELDEN RING", vec![], "Steam");
        assert_eq!(
            find_commands(&game),
            vec![
                vec!["find", "--api", "--steam-id", "1245620"],
                vec!["find", "--api", "ELDEN RING"],
            ]
        );
        let payload = parse_json(
            r#"{"games":{"Elden Ring":{"score":0.95},"Other":{"score":0.2}}}"#,
        );
        assert_eq!(best_find_match(&payload).as_deref(), Some("Elden Ring"));

        let settings = SaveSettings {
            enabled: true,
            format: SaveFormat::Zip,
            compression: SaveCompression::Zstd,
            full_limit: Some(3),
            differential_limit: Some(2),
            ..Default::default()
        };
        let cmd = backup_command(
            &settings,
            Path::new("/backups"),
            Some(Path::new("/pfx")),
            "Elden Ring",
        );
        assert_eq!(
            cmd,
            vec![
                "backup",
                "--force",
                "--api",
                "--no-cloud-sync",
                "--path",
                "/backups",
                "--format",
                "zip",
                "--compression",
                "zstd",
                "--wine-prefix",
                "/pfx",
                "--full-limit",
                "3",
                "--differential-limit",
                "2",
                "Elden Ring",
            ]
        );
    }

    #[test]
    fn backup_list_and_restore_use_runner_and_record_history() {
        let dir = tempfile::tempdir().unwrap();
        let game = crate::catalog::entry("steam", "42", "Portal", vec![], "Steam");
        let runner = FakeRunner::new(vec![
            ("find", r#"{"games":{"Portal":{"score":1.0}}}"#, 0),
            (
                "backup",
                r#"{"overall":{"totalGames":1,"processedFiles":4,"processedBytes":2048}}"#,
                0,
            ),
            (
                "backups",
                r#"{"games":{"Portal":{"backups":[{"name":"backup-20261208","when":"2026-12-08T10:00:00Z","os":"linux","locked":false},{"name":"backup-20261207","when":"2026-12-07T10:00:00Z","os":"windows","locked":true}]}}}"#,
                0,
            ),
            (
                "restore",
                r#"{"overall":{"processedFiles":4,"processedBytes":2048}}"#,
                0,
            ),
        ]);
        let settings = SaveSettings {
            enabled: true,
            ..Default::default()
        };
        let bin = Path::new("/fake/ludusavi");
        let res = backup_game_with(&runner, bin, dir.path(), &settings, &game, None);
        assert!(res.ran);
        assert!(res.error.is_none());
        assert_eq!(res.total_files, 4);
        assert_eq!(res.total_bytes, 2048);

        let history = load_history(dir.path());
        assert_eq!(history.get(&game.key).unwrap().game_name, "Portal");

        let (name, snaps) = list_snapshots_with(&runner, bin, dir.path(), &settings, &game).unwrap();
        assert_eq!(name, "Portal");
        assert_eq!(snaps.len(), 2);
        assert_eq!(snaps[0].name, "backup-20261208");
        assert!(snaps[1].locked);

        let restored = restore_snapshot_with(
            &runner,
            bin,
            dir.path(),
            &settings,
            "Portal",
            Some("backup-20261208"),
        )
        .unwrap();
        assert_eq!(restored.restored_files, 4);
        assert_eq!(restored.backup_name.as_deref(), Some("backup-20261208"));
    }

    #[test]
    fn select_release_asset_matches_platform() {
        let release = serde_json::json!({
            "assets": [
                {"name": "ludusavi-v0.29.0-linux.tar.gz", "browser_download_url": "https://example.com/linux.tar.gz"},
                {"name": "ludusavi-v0.29.0-win64.zip", "browser_download_url": "https://example.com/win64.zip"}
            ]
        });
        assert_eq!(
            select_release_asset(&release, "linux", "x86_64").unwrap().0,
            "ludusavi-v0.29.0-linux.tar.gz"
        );
        assert_eq!(
            select_release_asset(&release, "windows", "x86_64").unwrap().0,
            "ludusavi-v0.29.0-win64.zip"
        );
    }

    #[test]
    fn wine_prefix_resolves_direct_and_pfx_child() {
        let dir = tempfile::tempdir().unwrap();
        let direct = dir.path().join("direct");
        let compat = dir.path().join("compat");
        fs::create_dir_all(direct.join("drive_c")).unwrap();
        fs::create_dir_all(compat.join("pfx/drive_c")).unwrap();
        assert_eq!(resolve_wine_prefix(&direct), Some(direct));
        assert_eq!(resolve_wine_prefix(&compat), Some(compat.join("pfx")));
        assert_eq!(resolve_wine_prefix(&dir.path().join("empty")), None);
    }
}
