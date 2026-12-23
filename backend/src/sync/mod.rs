pub mod format;
pub mod merge;
pub mod rclone;

use crate::{
    backup,
    model::{LibraryGame, Report},
    platform, saves, storage,
};
use chrono::{Local, SecondsFormat, Utc};
use format::{CustomTierlist, DEVICES_DIR, DeviceFile, DeviceInfo, PlaySession, STATE_FILE};
pub use format::{CustomTierlist as SyncTierlist, DEFAULT_TIERLIST_ID};
use merge::{LocalGame, LocalGameSessions, LocalState, PersonalGame, SyncLedger};
use rclone::{Provider, Rclone, ServerConfig, remote_path};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const SETTINGS_FILE: &str = "sync.json";
pub const PERSONAL_STATE_FILE: &str = "personal-state.json";
pub const SESSIONS_FILE: &str = "sessions.json";
pub const LEDGER_FILE: &str = "sync-ledger.json";
pub const SYNC_DIR: &str = "Sync";
pub const BACKUPS_DIR: &str = "Backups";
pub const SAVES_DIR: &str = "Saves";
pub const SCREENSHOTS_DIR: &str = "Screenshots";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSettings {
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub provider: Provider,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub custom_remote: String,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default = "default_true")]
    pub sync_library: bool,
    #[serde(default)]
    pub sync_backups: bool,
    #[serde(default)]
    pub sync_saves: bool,
    #[serde(default)]
    pub sync_screenshots: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshots_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            device_id: String::new(),
            device_name: String::new(),
            provider: Provider::Folder,
            folder: String::new(),
            custom_remote: String::new(),
            server: ServerConfig::default(),
            sync_library: true,
            sync_backups: false,
            sync_saves: false,
            sync_screenshots: false,
            screenshots_dir: None,
            last_sync_at: None,
            last_summary: None,
            last_error: None,
        }
    }
}

impl SyncSettings {
    pub fn ensure_identity(&mut self) -> bool {
        let mut changed = false;
        if self.device_id.trim().is_empty() {
            self.device_id = uuid::Uuid::new_v4().to_string();
            changed = true;
        }
        if self.device_name.trim().is_empty() {
            let host = backup::hostname();
            self.device_name = if host.is_empty() {
                "Raesir PC".into()
            } else {
                host
            };
            changed = true;
        }
        changed
    }

    pub fn destination_configured(&self) -> bool {
        match self.provider {
            Provider::Folder => !self.folder.trim().is_empty(),
            Provider::Custom => !self.custom_remote.trim().is_empty(),
            _ => true,
        }
    }

    pub fn destination_label(&self) -> String {
        match self.provider {
            Provider::Folder => {
                if self.folder.trim().is_empty() {
                    "Not configured".into()
                } else {
                    self.folder.trim().to_owned()
                }
            }
            Provider::Custom => {
                if self.custom_remote.trim().is_empty() {
                    "No remote set".into()
                } else {
                    self.custom_remote.trim().to_owned()
                }
            }
            other => {
                let sub = if self.folder.trim().is_empty() {
                    "Raesir"
                } else {
                    self.folder.trim()
                };
                format!("{} · {sub}", other.label())
            }
        }
    }

    pub fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            id: self.device_id.clone(),
            name: self.device_name.clone(),
            os: std::env::consts::OS.to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

pub fn load_settings(data_dir: &Path) -> SyncSettings {
    let mut settings = fs::read_to_string(data_dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<SyncSettings>(&s).ok())
        .unwrap_or_default();
    if settings.ensure_identity() {
        let _ = save_settings(data_dir, &settings);
    }
    settings
}

pub fn save_settings(data_dir: &Path, settings: &SyncSettings) -> Result<(), String> {
    let mut settings = settings.clone();
    settings.ensure_identity();
    storage::write_json(&data_dir.join(SETTINGS_FILE), &settings)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersonalStateFile {
    #[serde(default)]
    games: BTreeMap<String, PersonalGame>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tierlists: BTreeMap<String, CustomTierlist>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionsStoreFile {
    #[serde(default)]
    games: BTreeMap<String, LocalGameSessions>,
}

pub fn load_local_state(data_dir: &Path, report: Option<&Report>) -> LocalState {
    let personal: PersonalStateFile = fs::read_to_string(data_dir.join(PERSONAL_STATE_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let sessions: SessionsStoreFile = fs::read_to_string(data_dir.join(SESSIONS_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let mut state = LocalState::default();
    if let Some(report) = report {
        for game in &report.catalog {
            state.games.insert(
                game.key.clone(),
                LocalGame {
                    personal: PersonalGame {
                        store: game.store.clone(),
                        id: game.id.clone(),
                        title: game.title.clone(),
                        ..Default::default()
                    },
                    playtime: game
                        .steam_play_history
                        .map(|h| format::Playtime {
                            minutes: h.minutes_played.unwrap_or(0),
                            first_played: None,
                            last_played: h.last_played.and_then(|ts| {
                                chrono::DateTime::from_timestamp(ts as i64, 0)
                                    .map(|d| d.to_rfc3339_opts(SecondsFormat::Secs, true))
                            }),
                            lowered: None,
                        })
                        .unwrap_or_default(),
                    sessions: Vec::new(),
                },
            );
        }
    }
    for (key, pg) in personal.games {
        let entry = state.games.entry(key).or_insert_with(|| LocalGame {
            personal: pg.clone(),
            ..Default::default()
        });
        entry.personal = pg;
    }
    state.tierlists = personal.tierlists;
    for (key, sg) in sessions.games {
        let entry = state.games.entry(key).or_insert_with(|| LocalGame {
            personal: PersonalGame {
                store: sg.store.clone(),
                id: sg.id.clone(),
                title: sg.title.clone(),
                ..Default::default()
            },
            ..Default::default()
        });
        entry.sessions = sg.sessions;
        if sg.playtime.minutes > entry.playtime.minutes || sg.playtime.lowered.is_some() {
            entry.playtime = sg.playtime;
        }
    }
    state
}

pub fn save_local_state(data_dir: &Path, state: &LocalState) -> Result<(), String> {
    let mut personal = PersonalStateFile::default();
    let mut sessions = SessionsStoreFile::default();
    for (key, game) in &state.games {
        if game.personal.favourite
            || game.personal.hidden
            || game.personal.rating.is_some()
            || game.personal.status.is_some()
            || game.personal.notes.is_some()
            || game.personal.tier.is_some()
            || !game.personal.tags.is_empty()
        {
            personal.games.insert(key.clone(), game.personal.clone());
        }
        if !game.sessions.is_empty()
            || game.playtime.minutes > 0
            || game.playtime.first_played.is_some()
            || game.playtime.lowered.is_some()
        {
            sessions.games.insert(
                key.clone(),
                LocalGameSessions {
                    store: game.personal.store.clone(),
                    id: game.personal.id.clone(),
                    title: game.personal.title.clone(),
                    playtime: game.playtime.clone(),
                    sessions: game.sessions.clone(),
                },
            );
        }
    }
    personal.tierlists = state.tierlists.clone();
    storage::write_json(&data_dir.join(PERSONAL_STATE_FILE), &personal)?;
    storage::write_json(&data_dir.join(SESSIONS_FILE), &sessions)?;
    Ok(())
}

pub const COMPLETION_STATUSES: &[(&str, &str)] = &[
    ("backlog", "Backlog"),
    ("playing", "Playing"),
    ("completed", "Completed"),
    ("dropped", "Dropped"),
];

pub const TIER_GRADES: &[&str] = &["S", "A", "B", "C", "D"];

fn load_personal_file(data_dir: &Path) -> PersonalStateFile {
    fs::read_to_string(data_dir.join(PERSONAL_STATE_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<PersonalStateFile>(&s).ok())
        .unwrap_or_default()
}

pub fn load_personal_map(data_dir: &Path) -> BTreeMap<String, PersonalGame> {
    load_personal_file(data_dir).games
}

pub fn save_personal_map(
    data_dir: &Path,
    games: &BTreeMap<String, PersonalGame>,
) -> Result<(), String> {
    let existing = load_personal_file(data_dir);
    let mut cleaned = PersonalStateFile {
        games: BTreeMap::new(),
        tierlists: existing.tierlists,
    };
    for (key, pg) in games {
        if pg.favourite
            || pg.hidden
            || pg.rating.is_some()
            || pg.status.is_some()
            || pg.notes.is_some()
            || pg.tier.is_some()
            || !pg.tags.is_empty()
        {
            cleaned.games.insert(key.clone(), pg.clone());
        }
    }
    storage::write_json(&data_dir.join(PERSONAL_STATE_FILE), &cleaned)
}

pub fn load_tierlists(data_dir: &Path) -> BTreeMap<String, CustomTierlist> {
    load_personal_file(data_dir).tierlists
}

fn save_tierlists(
    data_dir: &Path,
    tierlists: &BTreeMap<String, CustomTierlist>,
) -> Result<(), String> {
    let mut file = load_personal_file(data_dir);
    file.tierlists = tierlists.clone();
    storage::write_json(&data_dir.join(PERSONAL_STATE_FILE), &file)
}

pub fn create_tierlist(
    data_dir: &Path,
    name: String,
    played_only: bool,
) -> Result<(CustomTierlist, BTreeMap<String, CustomTierlist>), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Tierlist name cannot be empty.".into());
    }
    let mut tierlists = load_tierlists(data_dir);
    let id = uuid::Uuid::new_v4().to_string();
    let list = CustomTierlist {
        id: id.clone(),
        name: trimmed.to_owned(),
        played_only,
        created_at: crate::util::unix_now(),
        entries: BTreeMap::new(),
    };
    tierlists.insert(id, list.clone());
    save_tierlists(data_dir, &tierlists)?;
    Ok((list, tierlists))
}

pub fn rename_tierlist(
    data_dir: &Path,
    id: &str,
    name: String,
) -> Result<BTreeMap<String, CustomTierlist>, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Tierlist name cannot be empty.".into());
    }
    let mut tierlists = load_tierlists(data_dir);
    if let Some(list) = tierlists.get_mut(id) {
        list.name = trimmed.to_owned();
    } else if id == DEFAULT_TIERLIST_ID {
        tierlists.insert(
            id.to_owned(),
            CustomTierlist {
                id: id.to_owned(),
                name: trimmed.to_owned(),
                played_only: true,
                created_at: 0,
                entries: BTreeMap::new(),
            },
        );
    } else {
        return Err("Tierlist not found.".into());
    }
    save_tierlists(data_dir, &tierlists)?;
    Ok(tierlists)
}

pub fn set_tierlist_entry(
    data_dir: &Path,
    id: &str,
    game_key: &str,
    grade: Option<&str>,
) -> Result<BTreeMap<String, CustomTierlist>, String> {
    let mut tierlists = load_tierlists(data_dir);
    let Some(list) = tierlists.get_mut(id) else {
        return Err("Tierlist not found.".into());
    };
    match grade.filter(|g| TIER_GRADES.contains(g)) {
        Some(g) => {
            list.entries.insert(game_key.to_owned(), g.to_owned());
        }
        None => {
            list.entries.remove(game_key);
        }
    }
    save_tierlists(data_dir, &tierlists)?;
    Ok(tierlists)
}

pub fn delete_tierlist(
    data_dir: &Path,
    id: &str,
) -> Result<BTreeMap<String, CustomTierlist>, String> {
    let mut tierlists = load_tierlists(data_dir);
    tierlists.remove(id);
    save_tierlists(data_dir, &tierlists)?;
    Ok(tierlists)
}

pub fn update_personal_game(
    data_dir: &Path,
    game: &LibraryGame,
    mutate: impl FnOnce(&mut PersonalGame),
) -> Result<BTreeMap<String, PersonalGame>, String> {
    let mut map = load_personal_map(data_dir);
    let entry = map.entry(game.key.clone()).or_insert_with(|| PersonalGame {
        store: game.store.clone(),
        id: game.id.clone(),
        title: game.title.clone(),
        ..Default::default()
    });
    if entry.title.is_empty() {
        entry.title = game.title.clone();
    }
    mutate(entry);
    save_personal_map(data_dir, &map)?;
    Ok(map)
}

pub fn update_personal_bulk(
    data_dir: &Path,
    games: &[&LibraryGame],
    mutate: impl Fn(&mut PersonalGame),
) -> Result<BTreeMap<String, PersonalGame>, String> {
    let mut map = load_personal_map(data_dir);
    for game in games {
        let entry = map.entry(game.key.clone()).or_insert_with(|| PersonalGame {
            store: game.store.clone(),
            id: game.id.clone(),
            title: game.title.clone(),
            ..Default::default()
        });
        if entry.title.is_empty() {
            entry.title = game.title.clone();
        }
        mutate(entry);
    }
    save_personal_map(data_dir, &map)?;
    Ok(map)
}

pub fn all_collections(personal: &BTreeMap<String, PersonalGame>) -> Vec<String> {
    let mut set = std::collections::BTreeSet::new();
    for pg in personal.values() {
        for tag in &pg.tags {
            let t = tag.trim();
            if !t.is_empty() {
                set.insert(t.to_owned());
            }
        }
    }
    set.into_iter().collect()
}

pub fn record_session(
    data_dir: &Path,
    game: &LibraryGame,
    started_at: &str,
    ended_at: &str,
    duration_seconds: u64,
) -> Result<(), String> {
    if duration_seconds == 0 {
        return Ok(());
    }
    let mut state = load_local_state(data_dir, None);
    let entry = state.games.entry(game.key.clone()).or_insert_with(|| LocalGame {
        personal: PersonalGame {
            store: game.store.clone(),
            id: game.id.clone(),
            title: game.title.clone(),
            ..Default::default()
        },
        ..Default::default()
    });
    entry.sessions.push(PlaySession {
        started_at: started_at.to_owned(),
        ended_at: Some(ended_at.to_owned()),
        duration_seconds,
    });
    let added_minutes = (duration_seconds / 60).max(1);
    entry.playtime.minutes = entry.playtime.minutes.saturating_add(added_minutes);
    if entry.playtime.first_played.is_none() {
        entry.playtime.first_played = Some(started_at.to_owned());
    }
    entry.playtime.last_played = Some(ended_at.to_owned());
    save_local_state(data_dir, &state)
}

fn load_ledger(data_dir: &Path) -> SyncLedger {
    fs::read_to_string(data_dir.join(LEDGER_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_ledger(data_dir: &Path, ledger: &SyncLedger) -> Result<(), String> {
    storage::write_json(&data_dir.join(LEDGER_FILE), ledger)
}

pub enum Transport {
    Folder(PathBuf),
    Cloud { rclone: Rclone, root: String },
}

impl Transport {
    pub fn from_settings(data_dir: &Path, settings: &SyncSettings) -> Result<Self, String> {
        if settings.provider == Provider::Folder {
            let folder = settings.folder.trim();
            if folder.is_empty() {
                return Err("Choose a sync folder first.".into());
            }
            return Ok(Self::Folder(PathBuf::from(folder)));
        }
        let bin = rclone::ensure_binary(data_dir)?;
        if settings.provider == Provider::Custom {
            let root = settings.custom_remote.trim();
            if root.is_empty() || !root.contains(':') {
                return Err("Enter a valid rclone remote (for example, remote:Raesir).".into());
            }
            return Ok(Self::Cloud {
                rclone: Rclone { bin, config: None },
                root: root.to_owned(),
            });
        }
        let config = rclone::config_path(data_dir);
        if !config.is_file() {
            return Err(format!(
                "Connect {} before syncing.",
                settings.provider.label()
            ));
        }
        let folder = if settings.folder.trim().is_empty() {
            "Raesir"
        } else {
            settings.folder.trim()
        };
        Ok(Self::Cloud {
            rclone: Rclone {
                bin,
                config: Some(config),
            },
            root: remote_path(&format!("{}:", rclone::REMOTE_NAME), folder),
        })
    }

    pub fn pull_devices(&self, data_dir: &Path) -> Result<Vec<DeviceFile>, String> {
        match self {
            Self::Folder(folder) => {
                if !folder.is_dir() {
                    return Err(format!("Sync folder not found: {}", folder.display()));
                }
                Ok(read_devices_dir(&folder.join(SYNC_DIR)))
            }
            Self::Cloud { rclone, root } => {
                let mirror = data_dir.join("sync-mirror");
                fs::create_dir_all(&mirror).map_err(|e| e.to_string())?;
                rclone
                    .pull_devices(&remote_path(root, SYNC_DIR), &mirror)
                    .map_err(|e| e.to_string())?;
                Ok(read_devices_dir(&mirror))
            }
        }
    }

    pub fn push_device(&self, data_dir: &Path, own: &DeviceFile) -> Result<(), String> {
        let bytes = own.to_bytes();
        match self {
            Self::Folder(folder) => {
                if !folder.is_dir() {
                    return Err(format!("Sync folder not found: {}", folder.display()));
                }
                let dir = folder
                    .join(SYNC_DIR)
                    .join(DEVICES_DIR)
                    .join(&own.device.id);
                write_atomic(&dir.join(STATE_FILE), &bytes)
            }
            Self::Cloud { rclone, root } => {
                let outbox = data_dir.join("sync-mirror").join("outbox");
                let file = outbox.join(STATE_FILE);
                write_atomic(&file, &bytes)?;
                rclone
                    .push_device(&file, &remote_path(root, SYNC_DIR), &own.device.id)
                    .map_err(|e| e.to_string())
            }
        }
    }

    pub fn mirror_directory(&self, local_dir: &Path, subdir: &str) -> Result<usize, String> {
        if !local_dir.is_dir() {
            return Ok(0);
        }
        match self {
            Self::Folder(folder) => {
                let dest = folder.join(subdir);
                copy_tree_incremental(local_dir, &dest)
            }
            Self::Cloud { rclone, root } => {
                let remote = remote_path(root, subdir);
                rclone
                    .copy_dir(&local_dir.to_string_lossy(), &remote)
                    .map_err(|e| e.to_string())?;
                Ok(1)
            }
        }
    }
}

fn read_devices_dir(sync_root: &Path) -> Vec<DeviceFile> {
    let Ok(entries) = fs::read_dir(sync_root.join(DEVICES_DIR)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path().join(STATE_FILE);
        let Ok(bytes) = fs::read(&path) else { continue };
        if let Some(file) = DeviceFile::parse(&bytes) {
            out.push(file);
        }
    }
    out
}

fn copy_tree_incremental(src: &Path, dst: &Path) -> Result<usize, String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let mut copied = 0usize;
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((from_dir, to_dir)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&from_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let from = entry.path();
            let to = to_dir.join(entry.file_name());
            let Ok(meta) = fs::symlink_metadata(&from) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                fs::create_dir_all(&to).map_err(|e| e.to_string())?;
                stack.push((from, to));
            } else if meta.is_file() {
                let same = fs::metadata(&to).ok().is_some_and(|m| {
                    m.len() == meta.len()
                        && m.modified().ok() == meta.modified().ok()
                });
                if !same {
                    fs::copy(&from, &to)
                        .map_err(|e| format!("Could not copy {}: {e}", from.display()))?;
                    copied += 1;
                }
            }
        }
    }
    Ok(copied)
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| format!("{} has no parent", dest.display()))?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    temp.persist(dest).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn default_screenshots_dir() -> Option<PathBuf> {
    let home = platform::home()?;
    for candidate in [
        home.join("Pictures/Screenshots"),
        home.join("Pictures/Raesir"),
        home.join("Pictures"),
    ] {
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    pub pulled_devices: usize,
    pub fields_changed: usize,
    pub sessions_added: usize,
    pub playtime_updated: usize,
    pub backups_synced: bool,
    pub saves_synced: bool,
    pub screenshots_synced: bool,
}

impl SyncOutcome {
    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        if self.fields_changed > 0 {
            parts.push(format!("{} fields", self.fields_changed));
        }
        if self.sessions_added > 0 {
            parts.push(format!("{} sessions", self.sessions_added));
        }
        if self.playtime_updated > 0 {
            parts.push(format!("{} playtimes", self.playtime_updated));
        }
        if self.backups_synced {
            parts.push("backups".into());
        }
        if self.saves_synced {
            parts.push("saves".into());
        }
        if self.screenshots_synced {
            parts.push("screenshots".into());
        }
        if parts.is_empty() {
            "Up to date".into()
        } else {
            format!("Synced {}", parts.join(", "))
        }
    }
}

pub fn run_sync(data_dir: &Path, report: Option<&Report>) -> Result<SyncOutcome, String> {
    let mut settings = load_settings(data_dir);
    let transport = Transport::from_settings(data_dir, &settings)?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut outcome = SyncOutcome::default();

    let result = (|| -> Result<(), String> {
        if settings.sync_library {
            let remotes = transport.pull_devices(data_dir)?;
            outcome.pulled_devices = remotes
                .iter()
                .filter(|r| r.device.id != settings.device_id)
                .count();
            let local = load_local_state(data_dir, report);
            let ledger = load_ledger(data_dir);
            let merged = merge::merge(
                &local,
                ledger,
                &remotes,
                &settings.device_info(),
                &now,
            );
            save_local_state(data_dir, &merged.updated_local)?;
            save_ledger(data_dir, &merged.ledger)?;
            transport.push_device(data_dir, &merged.own_file)?;
            outcome.fields_changed = merged.summary.fields_changed;
            outcome.sessions_added = merged.summary.sessions_added;
            outcome.playtime_updated = merged.summary.playtime_updated;
        }

        if settings.sync_backups {
            let mut backup_cfg = backup::load_settings(data_dir);
            if backup_cfg.folder.trim().is_empty()
                && settings.provider == Provider::Folder
                && !settings.folder.trim().is_empty()
            {
                let dest = PathBuf::from(settings.folder.trim()).join(BACKUPS_DIR);
                let _ = fs::create_dir_all(&dest);
                backup_cfg.folder = dest.to_string_lossy().into_owned();
                let _ = backup::save_settings(data_dir, &backup_cfg);
            }
            let backup_run = backup::run(data_dir, false, Local::now());
            if let Some(err) = backup_run.error {
                return Err(err);
            }
            let backup_dir = PathBuf::from(backup_cfg.folder.trim());
            if backup_dir.is_dir() {
                if let Transport::Folder(ref folder) = transport
                    && folder.join(BACKUPS_DIR) == backup_dir
                {
                    outcome.backups_synced = true;
                } else {
                    transport.mirror_directory(&backup_dir, BACKUPS_DIR)?;
                    outcome.backups_synced = true;
                }
            }
        }

        if settings.sync_saves {
            let save_cfg = saves::load_settings(data_dir);
            let save_dir = save_cfg.effective_backup_dir(data_dir);
            if save_dir.is_dir() {
                transport.mirror_directory(&save_dir, SAVES_DIR)?;
                outcome.saves_synced = true;
            }
        }

        if settings.sync_screenshots {
            let shots_dir = settings
                .screenshots_dir
                .as_deref()
                .map(PathBuf::from)
                .or_else(default_screenshots_dir);
            if let Some(dir) = shots_dir.filter(|d| d.is_dir()) {
                transport.mirror_directory(&dir, SCREENSHOTS_DIR)?;
                outcome.screenshots_synced = true;
            }
        }
        Ok(())
    })();

    match result {
        Ok(()) => {
            settings.last_sync_at = Some(now);
            settings.last_summary = Some(outcome.summary_line());
            settings.last_error = None;
            let _ = save_settings(data_dir, &settings);
            Ok(outcome)
        }
        Err(err) => {
            settings.last_error = Some(err.clone());
            let _ = save_settings(data_dir, &settings);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_devices_sync_conflict_free_over_shared_folder() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        fs::create_dir(&shared).unwrap();
        let pc_a = dir.path().join("pc-a");
        let pc_b = dir.path().join("pc-b");
        fs::create_dir(&pc_a).unwrap();
        fs::create_dir(&pc_b).unwrap();

        let mut cfg_a = load_settings(&pc_a);
        cfg_a.folder = shared.to_string_lossy().into_owned();
        cfg_a.sync_library = true;
        save_settings(&pc_a, &cfg_a).unwrap();

        let mut cfg_b = load_settings(&pc_b);
        cfg_b.folder = shared.to_string_lossy().into_owned();
        cfg_b.sync_library = true;
        save_settings(&pc_b, &cfg_b).unwrap();

        let game = crate::catalog::entry("steam", "42", "Portal", vec![], "Steam");
        record_session(&pc_a, &game, "2026-12-08T10:00:00Z", "2026-12-08T10:45:00Z", 2700)
            .unwrap();
        let mut st_a = load_local_state(&pc_a, None);
        st_a.games.get_mut(&game.key).unwrap().personal.favourite = true;
        save_local_state(&pc_a, &st_a).unwrap();

        let report = Report {
            host_os: crate::model::Os::host(),
            games: vec![],
            libraries: vec![],
            volumes: vec![],
            linux_systems: vec![],
            warnings: vec![],
            owned_account: None,
            owned_source: String::new(),
            epic: Default::default(),
            ea: Default::default(),
            catalog: vec![game.clone()],
            scanned_at: 0,
        };

        let out_a = run_sync(&pc_a, Some(&report)).unwrap();
        assert_eq!(out_a.pulled_devices, 0);
        assert!(
            shared
                .join(SYNC_DIR)
                .join(DEVICES_DIR)
                .join(&cfg_a.device_id)
                .join(STATE_FILE)
                .is_file()
        );

        let out_b = run_sync(&pc_b, Some(&report)).unwrap();
        assert_eq!(out_b.pulled_devices, 1);
        assert_eq!(out_b.sessions_added, 1);
        assert_eq!(out_b.playtime_updated, 1);
        let merged_b = load_local_state(&pc_b, None);
        assert!(merged_b.games[&game.key].personal.favourite);
        assert_eq!(merged_b.games[&game.key].playtime.minutes, 45);
        assert_eq!(merged_b.games[&game.key].sessions.len(), 1);
    }

    #[test]
    fn custom_tierlists_persist_across_personal_game_updates() {
        let dir = tempfile::tempdir().unwrap();
        let game = crate::catalog::entry("steam", "42", "Portal", vec![], "Steam");
        let (created, all) = create_tierlist(dir.path(), "  Co-op Favorites  ".into(), false).unwrap();
        assert_eq!(created.name, "Co-op Favorites");
        assert_eq!(all.len(), 1);

        let all = set_tierlist_entry(dir.path(), &created.id, &game.key, Some("S")).unwrap();
        assert_eq!(
            all[&created.id].entries.get(&game.key).map(String::as_str),
            Some("S")
        );

        update_personal_game(dir.path(), &game, |pg| pg.tier = Some("A".into())).unwrap();
        let reloaded = load_tierlists(dir.path());
        assert_eq!(
            reloaded[&created.id].entries.get(&game.key).map(String::as_str),
            Some("S")
        );

        let all = rename_tierlist(dir.path(), &created.id, "All-Time".into()).unwrap();
        assert_eq!(all[&created.id].name, "All-Time");

        let all = delete_tierlist(dir.path(), &created.id).unwrap();
        assert!(all.is_empty());
    }
}
