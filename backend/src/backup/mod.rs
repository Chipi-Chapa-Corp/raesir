pub mod restore;
pub mod snapshot;

use crate::storage;
use chrono::{DateTime, Datelike, Local, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub const SETTINGS_FILE: &str = "backup.json";
pub const MANIFEST_FILE: &str = "manifest.json";
pub const FORMAT: u32 = 1;
pub const DEFAULT_KEEP: u32 = 10;

static RUNNING: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct Lock;

impl Lock {
    pub(crate) fn acquire() -> Option<Self> {
        RUNNING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    Collection,
    Settings,
    Mods,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Collection, Part::Settings, Part::Mods];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    Scheduled,
    Manual,
    BeforeRestore,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Schedule {
    Never,
    #[default]
    Daily,
    Weekly,
    Monthly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSettings {
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default = "default_keep")]
    pub keep: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_backup_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_backup_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

fn default_keep() -> u32 {
    DEFAULT_KEEP
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            folder: String::new(),
            schedule: Schedule::Daily,
            keep: DEFAULT_KEEP,
            last_backup_at: None,
            last_backup_path: None,
            last_error: None,
        }
    }
}

pub fn load_settings(data_dir: &Path) -> BackupSettings {
    fs::read_to_string(data_dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(data_dir: &Path, settings: &BackupSettings) -> Result<(), String> {
    storage::write_json(&data_dir.join(SETTINGS_FILE), settings)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub sha256: String,
    pub part: Part,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub games: usize,
    pub sessions: usize,
    pub files: usize,
    pub bytes: u64,
    pub new_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: u32,
    pub app_version: String,
    pub created_at: String,
    pub reason: Reason,
    pub host: String,
    pub home: String,
    pub data_root: String,
    pub parts: Vec<Part>,
    pub summary: Summary,
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub fn read(snapshot_dir: &Path) -> Result<Self, String> {
        let path = snapshot_dir.join(MANIFEST_FILE);
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("Could not parse {}: {e}", path.display()))
    }

    pub fn write(&self, snapshot_dir: &Path) -> Result<(), String> {
        storage::write_json(&snapshot_dir.join(MANIFEST_FILE), self)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunOutcome {
    pub ran: bool,
    pub skipped: Option<Skipped>,
    pub path: Option<PathBuf>,
    pub summary: Option<Summary>,
    pub pruned: usize,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    Disabled,
    NotDue,
    AlreadyRunning,
}

pub fn classify_rel(rel: &str) -> Option<Part> {
    if rel.is_empty()
        || rel.ends_with(".partial")
        || rel.ends_with(".lock")
        || rel.ends_with(".tmp")
        || rel.starts_with("tools/")
        || rel.starts_with("save-backups/")
        || rel.starts_with("sync-mirror/")
        || rel.starts_with("backups/")
        || rel.starts_with("downloads/")
        || rel.starts_with("staging/")
        || rel.starts_with("logs/")
        || rel.starts_with("mods/staging/")
        || rel.starts_with("mods/downloads/")
        || rel.starts_with("mods/archives/")
        || rel.starts_with("mods/cache/")
    {
        return None;
    }
    match rel {
        "ui.json"
        | "native-ui.json"
        | "saves.json"
        | "saves-history.json"
        | "sync.json"
        | "backup.json" => Some(Part::Settings),
        "personal-state.json"
        | "sessions.json"
        | "inventory.json"
        | "owned.json"
        | "epic-owned.json"
        | "xbox-owned.json"
        | "game-pass.json" => Some(Part::Collection),
        _ if rel.starts_with("overrides/") && rel.ends_with(".json") => Some(Part::Collection),
        _ if rel.starts_with("mods/") && rel.ends_with(".json") => Some(Part::Mods),
        _ => None,
    }
}

pub fn is_due(settings: &BackupSettings, now: DateTime<Local>) -> bool {
    if settings.folder.trim().is_empty() || settings.schedule == Schedule::Never {
        return false;
    }
    let Some(last) = settings
        .last_backup_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
    else {
        return true;
    };
    let last = last.with_timezone(&Local);
    match settings.schedule {
        Schedule::Never => false,
        Schedule::Daily => now.format("%Y-%m-%d").to_string() != last.format("%Y-%m-%d").to_string(),
        Schedule::Weekly => (now - last) >= chrono::Duration::days(7),
        Schedule::Monthly => now.year() != last.year() || now.month() != last.month(),
    }
}

pub fn ready_folder(folder: &str, create_last: bool) -> Result<PathBuf, String> {
    let path = PathBuf::from(folder.trim());
    if folder.trim().is_empty() {
        return Err("Backup folder is not configured.".into());
    }
    if path.exists() && !path.is_dir() {
        return Err(format!("{} is not a folder.", path.display()));
    }
    if !path.is_dir() {
        if !create_last || !path.parent().is_some_and(Path::is_dir) {
            return Err("Backup folder was not found. Is its drive connected?".into());
        }
        fs::create_dir(&path)
            .map_err(|e| format!("Could not create {}: {e}", path.display()))?;
    }
    Ok(path)
}

pub fn run_now(data_dir: &Path, force: bool) -> RunOutcome {
    run(data_dir, force, Local::now())
}

pub fn run(data_dir: &Path, force: bool, now: DateTime<Local>) -> RunOutcome {
    let mut settings = load_settings(data_dir);
    if settings.folder.trim().is_empty() {
        return RunOutcome {
            skipped: Some(Skipped::Disabled),
            ..Default::default()
        };
    }
    if !force && !is_due(&settings, now) {
        return RunOutcome {
            skipped: Some(Skipped::NotDue),
            ..Default::default()
        };
    }
    let Some(_lock) = Lock::acquire() else {
        return RunOutcome {
            skipped: Some(Skipped::AlreadyRunning),
            ..Default::default()
        };
    };
    let reason = if force {
        Reason::Manual
    } else {
        Reason::Scheduled
    };
    let at = now
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    let result = ready_folder(&settings.folder, force)
        .and_then(|folder| snapshot::create(data_dir, &folder, &Part::ALL, reason, now).map(|c| (folder, c)));
    match result {
        Ok((folder, created)) => {
            let pruned = snapshot::prune(&folder, settings.keep).len();
            settings.last_backup_at = Some(at);
            settings.last_backup_path = Some(created.path.to_string_lossy().into_owned());
            settings.last_error = None;
            let _ = save_settings(data_dir, &settings);
            RunOutcome {
                ran: true,
                skipped: None,
                path: Some(created.path),
                summary: Some(created.summary),
                pruned,
                error: None,
            }
        }
        Err(error) => {
            settings.last_error = Some(error.clone());
            let _ = save_settings(data_dir, &settings);
            RunOutcome {
                error: Some(error),
                ..Default::default()
            }
        }
    }
}

pub(crate) fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_default()
}

pub(crate) fn summarize_data(data_dir: &Path) -> Summary {
    let games = fs::read_to_string(data_dir.join("inventory.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("catalog")?.as_array().map(Vec::len))
        .unwrap_or(0);
    let sessions = fs::read_to_string(data_dir.join("sessions.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("games")?
                .as_object()
                .map(|m| {
                    m.values()
                        .filter_map(|g| g.get("sessions")?.as_array().map(Vec::len))
                        .sum()
                })
        })
        .unwrap_or(0);
    Summary {
        games,
        sessions,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32, h: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
    }

    #[test]
    fn schedule_due_rules_and_missing_drive_safety() {
        let now = at(2026, 12, 8, 12);
        let mut s = BackupSettings {
            folder: "/backups".into(),
            schedule: Schedule::Daily,
            ..Default::default()
        };
        assert!(is_due(&s, now));
        s.last_backup_at = Some(at(2026, 12, 8, 2).with_timezone(&Utc).to_rfc3339());
        assert!(!is_due(&s, now));
        s.last_backup_at = Some(at(2026, 12, 7, 23).with_timezone(&Utc).to_rfc3339());
        assert!(is_due(&s, now));

        s.schedule = Schedule::Weekly;
        s.last_backup_at = Some(at(2026, 12, 2, 13).with_timezone(&Utc).to_rfc3339());
        assert!(!is_due(&s, now));
        s.last_backup_at = Some(at(2026, 12, 1, 12).with_timezone(&Utc).to_rfc3339());
        assert!(is_due(&s, now));

        s.schedule = Schedule::Monthly;
        s.last_backup_at = Some(at(2026, 12, 1, 0).with_timezone(&Utc).to_rfc3339());
        assert!(!is_due(&s, now));
        s.last_backup_at = Some(at(2026, 11, 30, 23).with_timezone(&Utc).to_rfc3339());
        assert!(is_due(&s, now));

        let tmp = tempfile::tempdir().unwrap();
        let unmounted = tmp.path().join("media/usb/backups");
        assert!(ready_folder(&unmounted.to_string_lossy(), true).is_err());
        assert!(!tmp.path().join("media").exists());
    }
}
