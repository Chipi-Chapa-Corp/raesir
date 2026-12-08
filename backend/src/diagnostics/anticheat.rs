use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, SystemTime};

pub const DATABASE_URL: &str =
    "https://raw.githubusercontent.com/AreWeAntiCheatYet/AreWeAntiCheatYet/HEAD/games.json";
const CACHE_FILE: &str = "areweanticheatyet.json";
const CACHE_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AntiCheatStatus {
    Supported,
    Running,
    Broken,
    Denied,
    Planned,
}

impl AntiCheatStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "supported" => Some(Self::Supported),
            "running" => Some(Self::Running),
            "broken" => Some(Self::Broken),
            "denied" => Some(Self::Denied),
            "planned" => Some(Self::Planned),
            _ => None,
        }
    }

    pub fn blocks_linux(self) -> bool {
        matches!(self, Self::Denied | Self::Broken | Self::Planned)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Supported => "Supported on Linux",
            Self::Running => "Running on Linux",
            Self::Broken => "Broken on Linux",
            Self::Denied => "Denied on Linux",
            Self::Planned => "Planned for Linux",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntiCheatEntry {
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub anticheats: Vec<String>,
    #[serde(default, rename = "storeIds")]
    pub store_ids: StoreIds,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreIds {
    #[serde(default)]
    pub steam: Option<String>,
    #[serde(default)]
    pub epic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntiCheatMatch {
    pub names: Vec<String>,
    pub status: AntiCheatStatus,
    pub source: &'static str,
}

fn normalize_title(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn load_cached(cache_dir: &Path) -> Vec<AntiCheatEntry> {
    std::fs::read_to_string(cache_dir.join(CACHE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn refresh_cache_if_needed(cache_dir: &Path) -> Result<bool, String> {
    if std::env::var_os("RAESIR_DISABLE_NETWORK").is_some() {
        return Ok(false);
    }
    let path = cache_dir.join(CACHE_FILE);
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < CACHE_MAX_AGE);
    if fresh {
        return Ok(false);
    }
    let body = crate::http::get_text(DATABASE_URL, &[])?;
    let entries: Vec<AntiCheatEntry> = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if entries.is_empty() {
        return Err("AreWeAntiCheatYet returned an empty game list".into());
    }
    crate::storage::write_json(&path, &entries)?;
    Ok(true)
}

pub fn lookup(
    entries: &[AntiCheatEntry],
    store: &str,
    game_id: &str,
    title: &str,
    install_dir: Option<&Path>,
) -> Option<AntiCheatMatch> {
    if let Some(entry) = entries.iter().find(|entry| {
        (store == "steam"
            && entry
                .store_ids
                .steam
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(game_id)))
            || ((store == "epic" || store == "epic_v2")
                && entry
                    .store_ids
                    .epic
                    .as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(game_id)))
    }) && let Some(status) = AntiCheatStatus::parse(&entry.status)
    {
        return Some(AntiCheatMatch {
            names: entry.anticheats.clone(),
            status,
            source: "AreWeAntiCheatYet",
        });
    }

    let wanted = normalize_title(title);
    if !wanted.is_empty()
        && let Some(entry) = entries
            .iter()
            .find(|entry| normalize_title(&entry.name) == wanted)
        && let Some(status) = AntiCheatStatus::parse(&entry.status)
    {
        return Some(AntiCheatMatch {
            names: entry.anticheats.clone(),
            status,
            source: "AreWeAntiCheatYet",
        });
    }

    let local = install_dir.map(detect_local_anticheat).unwrap_or_default();
    if !local.is_empty() {
        return Some(AntiCheatMatch {
            names: local,
            status: AntiCheatStatus::Running,
            source: "Game files",
        });
    }

    None
}

pub fn detect_local_anticheat(game_dir: &Path) -> Vec<String> {
    let checks: [(&str, &[&str]); 5] = [
        (
            "Easy Anti-Cheat",
            &[
                "EasyAntiCheat",
                "EasyAntiCheat_EOS",
                "easyanticheat_x64.dll",
                "easyanticheat_x86.dll",
            ],
        ),
        (
            "BattlEye",
            &["BattlEye", "BEService_x64.exe", "BEClient_x64.dll"],
        ),
        ("Vanguard", &["vgk.sys", "vgc.exe"]),
        ("nProtect GameGuard", &["GameGuard", "GameMon.des"]),
        ("EA Javelin Anticheat", &["EAAntiCheat.GameServiceLauncher.exe"]),
    ];
    let mut found = Vec::new();
    for (name, markers) in checks {
        if markers.iter().any(|marker| game_dir.join(marker).exists()) {
            found.push(name.to_owned());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_by_steam_id_title_and_local_files() {
        let entries = vec![
            AntiCheatEntry {
                name: "Apex Legends".into(),
                status: "Denied".into(),
                anticheats: vec!["Easy Anti-Cheat".into()],
                store_ids: StoreIds {
                    steam: Some("1172470".into()),
                    epic: None,
                },
            },
            AntiCheatEntry {
                name: "Elden Ring".into(),
                status: "Supported".into(),
                anticheats: vec!["Easy Anti-Cheat".into()],
                store_ids: StoreIds::default(),
            },
        ];

        let by_id = lookup(&entries, "steam", "1172470", "Different Name", None).unwrap();
        assert_eq!(by_id.status, AntiCheatStatus::Denied);
        assert!(by_id.status.blocks_linux());
        assert_eq!(by_id.names, vec!["Easy Anti-Cheat"]);

        let by_title = lookup(&entries, "epic", "abc", "ELDEN RING!", None).unwrap();
        assert_eq!(by_title.status, AntiCheatStatus::Supported);
        assert!(!by_title.status.blocks_linux());

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("BattlEye")).unwrap();
        let by_files = lookup(&entries, "steam", "999999", "Unknown Game", Some(dir.path())).unwrap();
        assert_eq!(by_files.names, vec!["BattlEye"]);
        assert_eq!(by_files.source, "Game files");
    }
}
