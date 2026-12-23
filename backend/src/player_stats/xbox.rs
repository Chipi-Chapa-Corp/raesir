use super::{Achievement, PlayerStats, number};
use crate::{catalog, ferestre::account, model::LibraryGame, storage, util, xbox_store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const PLAY_HISTORY_FILE: &str = "xbox-playtime.json";
const PLAY_HISTORY_TTL_SECS: u64 = 1800;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct XboxPlayHistoryEntry {
    pub title_id: String,
    pub name: String,
    pub minutes_played: u64,
    pub last_played: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct XboxPlayHistoryCache {
    profile: String,
    fetched_at: u64,
    entries: Vec<XboxPlayHistoryEntry>,
}

fn play_history_path(cache_root: &Path) -> PathBuf {
    cache_root.join(PLAY_HISTORY_FILE)
}

fn load_play_history_cache(cache_root: &Path) -> Option<XboxPlayHistoryCache> {
    let bytes = super::read(&play_history_path(cache_root), 4 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn cached_play_history(cache_root: &Path) -> Vec<XboxPlayHistoryEntry> {
    let Some(cache) = load_play_history_cache(cache_root) else {
        return Vec::new();
    };
    if let Some(profile) = account::player_profile()
        && cache.profile != profile
    {
        return Vec::new();
    }
    cache.entries
}

pub(crate) fn refresh_play_history(cache_root: &Path, force: bool) -> Vec<XboxPlayHistoryEntry> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return cached_play_history(cache_root);
    }
    static REFRESH_LOCK: Mutex<()> = Mutex::new(());
    let _guard = REFRESH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(profile) = account::player_profile() else {
        return Vec::new();
    };
    let now = util::unix_now();
    if !force
        && let Some(cache) = load_play_history_cache(cache_root)
        && cache.profile == profile
        && now.saturating_sub(cache.fetched_at) < PLAY_HISTORY_TTL_SECS
    {
        return cache.entries;
    }
    let Ok(client) = account::xodus_client() else {
        return cached_play_history(cache_root);
    };
    let Some(raw) = account::player_title_history(&client, &profile, Duration::from_secs(20)) else {
        return cached_play_history(cache_root);
    };
    let (xuid, mut entries) = parse_title_history(&raw);
    if let Some(xuid) = xuid
        && !entries.is_empty()
    {
        let mut minutes_by_tid: HashMap<String, u64> = HashMap::new();
        for chunk in entries.chunks(50) {
            let ids: Vec<&str> = chunk.iter().map(|e| e.title_id.as_str()).collect();
            if let Some(batch) = account::player_minutes_played_batch(
                &client,
                &profile,
                &xuid,
                &ids,
                Duration::from_secs(15),
            ) {
                merge_minutes_played_batch(&batch, &mut minutes_by_tid);
            }
        }
        for entry in &mut entries {
            if let Some(&mins) = minutes_by_tid.get(&entry.title_id) {
                entry.minutes_played = mins;
            }
        }
    }
    let _ = storage::write_json(
        &play_history_path(cache_root),
        &XboxPlayHistoryCache {
            profile,
            fetched_at: now,
            entries: entries.clone(),
        },
    );
    entries
}

fn parse_title_history(value: &Value) -> (Option<String>, Vec<XboxPlayHistoryEntry>) {
    let xuid = value["xuid"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let mut entries = Vec::new();
    let Some(titles) = value["titles"].as_array() else {
        return (xuid, entries);
    };
    for title in titles {
        if title["type"].as_str() != Some("Game") {
            continue;
        }
        let Some(title_id) = title["titleId"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(name) = title["name"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let last_played = title
            .pointer("/titleHistory/lastTimePlayed")
            .and_then(Value::as_str)
            .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
            .and_then(|dt| u64::try_from(dt.timestamp()).ok())
            .filter(|&ts| ts > 0);
        entries.push(XboxPlayHistoryEntry {
            title_id: title_id.to_owned(),
            name: name.to_owned(),
            minutes_played: 0,
            last_played,
        });
    }
    (xuid, entries)
}

fn merge_minutes_played_batch(value: &Value, out: &mut HashMap<String, u64>) {
    let Some(groups) = value["statlistscollection"].as_array() else {
        return;
    };
    for group in groups {
        let Some(stats) = group["stats"].as_array() else {
            continue;
        };
        for stat in stats {
            let Some(tid) = stat["titleid"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let mins = stat["value"]
                .as_u64()
                .or_else(|| stat["value"].as_str().and_then(|s| s.parse::<u64>().ok()));
            if let Some(mins) = mins.filter(|&m| m > 0) {
                let slot = out.entry(tid.to_owned()).or_default();
                *slot = (*slot).max(mins);
            }
        }
    }
}

fn xbox_title_match_key(title: &str) -> String {
    const EXTRA_SUFFIXES: &[&str] = &[
        "(game preview)",
        "(battlemode)",
        "(xbox one)",
        "(xbox series x|s)",
        "for xbox series x|s",
        "(pc)",
        "(windows)",
        "(windows 10)",
        "(win10)",
        "digital standard edition",
        "standard edition",
        "windows 10 edition",
        "windows edition",
        "pc edition",
        "for windows 10",
        "for windows",
        "base game",
        "windows 10",
        "windows",
        "pc",
    ];
    let mut current = title.trim();
    loop {
        let lower = current.to_ascii_lowercase();
        let mut stripped = None;
        for &suffix in EXTRA_SUFFIXES {
            if let Some(prefix) = lower.strip_suffix(suffix) {
                let boundary = prefix.is_empty()
                    || prefix
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_alphanumeric());
                if boundary {
                    let candidate = current[..prefix.len()].trim_end_matches(|c: char| {
                        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '·' | '|' | '/')
                    });
                    if !candidate.is_empty() {
                        stripped = Some(candidate);
                        break;
                    }
                }
            }
        }
        match stripped {
            Some(next) if next.len() < current.len() => current = next,
            _ => return catalog::title_key(current),
        }
    }
}

pub(crate) fn match_play_history<'a>(
    game: &LibraryGame,
    entries: &'a [XboxPlayHistoryEntry],
) -> Option<&'a XboxPlayHistoryEntry> {
    if entries.is_empty() {
        return None;
    }
    let game_key = xbox_title_match_key(&game.title);
    if game_key.is_empty() {
        return None;
    }
    entries
        .iter()
        .filter(|entry| {
            let ek = xbox_title_match_key(&entry.name);
            !ek.is_empty() && ek == game_key
        })
        .max_by_key(|entry| (entry.minutes_played, entry.last_played.unwrap_or(0)))
}

pub(super) fn cached(game: &LibraryGame) -> PlayerStats {
    if !xbox_store::product_id(&game.id) {
        return PlayerStats::default();
    }
    let Some(profile) = account::player_profile() else {
        return PlayerStats::default();
    };
    PlayerStats {
        account: profile,
        source: "Xbox".into(),
        ..Default::default()
    }
}

pub(super) fn refresh(game: &LibraryGame, stats: &mut PlayerStats, cache_root: &Path) -> bool {
    if stats.account.is_empty() {
        return false;
    }
    let history = refresh_play_history(cache_root, false);
    let mut updated_playtime = false;
    if let Some(entry) = match_play_history(game, &history) {
        if entry.minutes_played > 0 {
            let secs = entry.minutes_played.saturating_mul(60);
            stats.playtime_seconds = Some(stats.playtime_seconds.unwrap_or(0).max(secs));
            updated_playtime = true;
        }
        if entry.last_played.is_some() {
            stats.last_played = stats.last_played.max(entry.last_played);
            updated_playtime = true;
        }
    }
    let Ok(client) = account::xodus_client() else {
        return updated_playtime;
    };
    let Some(title_id) = xbox_store::achievement_title_id(&game.id) else {
        return updated_playtime;
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    let result = fetch(title_id, |continuation| {
        let timeout = deadline.checked_duration_since(Instant::now())?;
        account::player_achievement_page(
            &client,
            &stats.account,
            title_id,
            continuation,
            timeout.min(Duration::from_secs(10)),
        )
    });
    let Some(achievements) = result else {
        return updated_playtime;
    };
    stats.total = Some(achievements.len());
    stats.unlocked_count = Some(achievements.iter().filter(|a| a.unlocked).count());
    stats.achievements = achievements;
    stats.partial = false;
    true
}

fn fetch(
    title_id: u32,
    mut page: impl FnMut(Option<&str>) -> Option<Value>,
) -> Option<Vec<Achievement>> {
    let mut achievements = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_tokens = HashSet::new();
    let mut continuation: Option<String> = None;
    for _ in 0..10 {
        let value = page(continuation.as_deref())?;
        for row in value["achievements"].as_array()? {
            if row["isRevoked"] == true {
                continue;
            }
            if let Some(titles) = row["titleAssociations"].as_array()
                && !titles.iter().any(|title| {
                    title["id"].as_u64() == Some(u64::from(title_id))
                        || title["id"].as_str().and_then(|id| id.parse().ok()) == Some(title_id)
                })
            {
                continue;
            }
            let achievement = parse(row)?;
            if seen_ids.insert(achievement.id.clone()) {
                achievements.push(achievement);
            }
        }
        let token = &value["pagingInfo"]["continuationToken"];
        if token.is_null() || token.as_str() == Some("") {
            return Some(achievements);
        }
        let token = token.as_str()?.to_owned();
        if token.len() > 4096 || !seen_tokens.insert(token.clone()) {
            return None;
        }
        continuation = Some(token);
    }
    None
}

fn parse(row: &Value) -> Option<Achievement> {
    let id = row["id"].as_str().filter(|id| !id.is_empty())?;
    let id = match row["serviceConfigId"].as_str() {
        Some(scid) => format!("{scid}:{id}"),
        None => id.to_owned(),
    };
    let unlocked = row["progressState"]
        .as_str()
        .or_else(|| row.pointer("/progression/achievementState")?.as_str())?
        .eq_ignore_ascii_case("Achieved");
    let mut description = if unlocked {
        "description"
    } else {
        "lockedDescription"
    };
    if unlocked && row[description].as_str().is_none_or(str::is_empty) {
        description = "lockedDescription";
    }
    let icon = row["mediaAssets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|asset| asset["type"] == "Icon")
        .filter_map(|asset| asset["url"].as_str())
        .find(|url| url.starts_with("https://"))
        .unwrap_or_default()
        .to_owned();
    let unlocked_at = unlocked
        .then(|| row.pointer("/progression/timeUnlocked")?.as_str())
        .flatten()
        .and_then(|timestamp| chrono::DateTime::parse_from_rfc3339(timestamp).ok())
        .and_then(|date| u64::try_from(date.timestamp()).ok());
    let progress = row
        .pointer("/progression/requirements")
        .and_then(Value::as_array)
        .and_then(|requirements| match requirements.as_slice() {
            [requirement] => {
                let current = number(&requirement["current"])?;
                let target = number(&requirement["target"])?;
                (target > 0.).then(|| (current / target).clamp(0., 1.))
            }
            _ => None,
        });
    Some(Achievement {
        id,
        name: row["name"].as_str().unwrap_or("Hidden achievement").into(),
        description: row[description].as_str().unwrap_or_default().into(),
        icon,
        unlocked,
        hidden: row["isSecret"] == true,
        unlocked_at,
        progress,
        rarity: row
            .pointer("/rarity/currentPercentage")
            .and_then(number)
            .filter(|n| (0. ..=100.).contains(n)),
        group: None,
        grade: None,
        points: None,
        hardcore: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paged_achievements_keep_progress_and_hide_locked_secrets() {
        let unlocked = json!({
            "id": "1", "serviceConfigId": "a", "name": "Welcome",
            "description": "Finished the first quest", "progressState": "Achieved",
            "titleAssociations": [{"id": 123}], "isSecret": true,
            "progression": {"timeUnlocked": "2026-11-21T19:12:00Z"},
            "mediaAssets": [{"type": "Icon", "url": "https://images.example/icon.png"}],
            "rarity": {"currentPercentage": 3.5}
        });
        let locked = json!({
            "id": "1", "serviceConfigId": "b", "name": "Explorer",
            "description": "Contains a spoiler", "lockedDescription": "Explore more",
            "progressState": "InProgress", "titleAssociations": [{"id": "123"}],
            "isSecret": true,
            "progression": {"requirements": [{"current": "2", "target": "5"}]}
        });
        let achievements = fetch(123, |token| match token {
            None => Some(json!({
                "achievements": [unlocked, {"titleAssociations": [{"id": 456}]}],
                "pagingInfo": {"continuationToken": "next"}
            })),
            Some("next") => Some(json!({
                "achievements": [unlocked, locked, {"isRevoked": true}],
                "pagingInfo": {"continuationToken": null}
            })),
            _ => None,
        })
        .unwrap();
        let [earned, in_progress] = achievements.as_slice() else {
            panic!("Expected distinct achievements in both service configurations");
        };
        assert!(earned.unlocked && !earned.concealed());
        assert!(earned.unlocked_at.is_some());
        assert_eq!(earned.icon, "https://images.example/icon.png");
        assert_eq!(earned.rarity, Some(3.5));
        assert!(in_progress.concealed());
        assert_eq!(in_progress.completion(), 0.4);
        assert_eq!(in_progress.description, "Explore more");
    }

    #[test]
    fn parses_xbox_title_history_and_matches_catalog_games_with_minutes() {
        let history_raw = json!({
            "xuid": "2535411957130904",
            "titles": [
                {
                    "titleId": "1479758055",
                    "name": "Batman™: Arkham Knight",
                    "type": "Game",
                    "titleHistory": { "lastTimePlayed": "2024-06-13T18:20:05Z" }
                },
                {
                    "titleId": "1732013402",
                    "name": "Grounded 2 (Game Preview)",
                    "type": "Game",
                    "titleHistory": { "lastTimePlayed": "2026-12-08T15:39:47Z" }
                },
                {
                    "titleId": "999",
                    "name": "Xbox Store App",
                    "type": "Application"
                }
            ]
        });
        let (xuid, mut entries) = parse_title_history(&history_raw);
        assert_eq!(xuid.as_deref(), Some("2535411957130904"));
        assert_eq!(entries.len(), 2);

        let batch = json!({
            "statlistscollection": [{
                "stats": [
                    { "titleid": "1479758055", "value": "420" },
                    { "titleid": "1732013402", "value": "792" }
                ]
            }]
        });
        let mut mins = HashMap::new();
        merge_minutes_played_batch(&batch, &mut mins);
        for e in &mut entries {
            if let Some(&m) = mins.get(&e.title_id) {
                e.minutes_played = m;
            }
        }

        let batman = catalog::entry("xbox", "BSLX1RNXR6H7", "Batman™: Arkham Knight", vec![], "gp");
        let grounded2 = catalog::entry("xbox", "9P77PG7DK0W2", "Grounded 2", vec![], "gp");
        assert_eq!(match_play_history(&batman, &entries).unwrap().minutes_played, 420);
        assert_eq!(match_play_history(&grounded2, &entries).unwrap().minutes_played, 792);
    }

    #[test]
    fn incomplete_or_invalid_results_cannot_replace_the_cache() {
        let first = || json!({"achievements": [], "pagingInfo": {"continuationToken": "next"}});
        assert!(fetch(123, |token| token.is_none().then(first)).is_none());
        assert!(fetch(123, |_| Some(first())).is_none());
        assert!(fetch(123, |_| Some(json!({"achievements": [{}]}))).is_none());
        assert_eq!(
            fetch(123, |_| Some(json!({"achievements": []})))
                .unwrap()
                .len(),
            0
        );
    }
}
