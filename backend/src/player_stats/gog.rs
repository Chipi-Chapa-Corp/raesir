use super::*;
use crate::gog::{self, comet};
use chrono::DateTime;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::time::Duration;

const GAMEPLAY_BASE: &str = "https://gameplay.gog.com";

#[derive(Debug, Deserialize)]
struct GogApiItem {
    #[serde(default)]
    achievement_id: String,
    #[serde(default)]
    achievement_key: String,
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    image_url_unlocked: String,
    #[serde(default)]
    image_url_locked: String,
    #[serde(default)]
    rarity: Option<f64>,
    #[serde(default)]
    date_unlocked: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct CometRow {
    id: i64,
    key: String,
    name: String,
    description: String,
    visible: bool,
    unlock_time: Option<String>,
    icon_locked: String,
    icon: String,
    rarity: Option<f64>,
}

impl CometRow {
    fn achievement_id(&self) -> String {
        if self.key.is_empty() {
            self.id.to_string()
        } else {
            self.key.clone()
        }
    }

    fn unlocked(&self) -> bool {
        self.unlock_time
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
    }

    fn to_achievement(&self) -> Achievement {
        let unlocked = self.unlocked();
        Achievement {
            id: self.achievement_id(),
            name: self.name.clone(),
            description: self.description.clone(),
            icon: if unlocked || self.icon_locked.is_empty() {
                self.icon.clone()
            } else {
                self.icon_locked.clone()
            },
            unlocked,
            hidden: !self.visible,
            unlocked_at: self
                .unlock_time
                .as_deref()
                .and_then(parse_gog_date)
                .filter(|_| unlocked),
            progress: None,
            rarity: self.rarity.filter(|r| r.is_finite() && (0. ..=100.).contains(r)),
            ..Default::default()
        }
    }
}

pub(crate) fn parse_gog_date(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let dt = DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%z")
        .or_else(|_| DateTime::parse_from_rfc3339(text))
        .ok()?;
    u64::try_from(dt.timestamp()).ok().filter(|&t| t > 0)
}

fn read_comet_db(db: &Path) -> Result<Vec<CometRow>, String> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let mut stmt = conn
        .prepare(
            "SELECT id, key, name, description, visible_while_locked, unlock_time, image_url_locked, image_url_unlocked, rarity \
             FROM achievement ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(CometRow {
                id: r.get(0)?,
                key: r.get(1)?,
                name: r.get(2)?,
                description: r.get(3)?,
                visible: r.get::<_, i64>(4)? != 0,
                unlock_time: r.get(5)?,
                icon_locked: r.get(6)?,
                icon: r.get(7)?,
                rarity: r.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub(crate) fn parse_gameplay_api(doc: &serde_json::Value) -> Option<Vec<Achievement>> {
    let items: Vec<GogApiItem> = serde_json::from_value(doc.get("items")?.clone()).ok()?;
    Some(
        items
            .into_iter()
            .map(|i| {
                let unlocked = i
                    .date_unlocked
                    .as_deref()
                    .is_some_and(|d| !d.trim().is_empty());
                let unlocked_at = i.date_unlocked.as_deref().and_then(parse_gog_date);
                Achievement {
                    id: if i.achievement_key.is_empty() {
                        i.achievement_id
                    } else {
                        i.achievement_key
                    },
                    name: i.name,
                    description: i.description,
                    icon: if unlocked || i.image_url_locked.is_empty() {
                        i.image_url_unlocked
                    } else {
                        i.image_url_locked
                    },
                    unlocked,
                    hidden: !i.visible,
                    unlocked_at: unlocked_at.filter(|_| unlocked),
                    progress: None,
                    rarity: i.rarity.filter(|r| r.is_finite() && (0. ..=100.).contains(r)),
                    ..Default::default()
                }
            })
            .collect(),
    )
}

fn comet_db_for_game(game: &LibraryGame, data_dir: &Path, user_id: &str) -> Option<PathBuf> {
    let comet_dir = comet::comet_data_dir()?;
    let install_path = game
        .installations
        .iter()
        .find(|i| crate::catalog::local(std::slice::from_ref(i)))
        .map(|i| Path::new(&i.path));
    let client_id = gog::client_id_for_game(data_dir, &game.id, install_path)?;
    let db = comet::gameplay_db(&comet_dir, &client_id, user_id);
    db.is_file().then_some(db)
}

fn merge_comet_rows(stats: &mut PlayerStats, rows: &[CometRow]) {
    if rows.is_empty() {
        return;
    }
    if stats.achievements.is_empty() {
        stats.achievements = rows.iter().map(CometRow::to_achievement).collect();
    } else {
        for row in rows {
            let id = row.achievement_id();
            match stats.achievements.iter_mut().find(|a| a.id == id) {
                Some(a) if row.unlocked() && !a.unlocked => {
                    a.unlocked = true;
                    a.unlocked_at = row.unlock_time.as_deref().and_then(parse_gog_date);
                    if !row.icon.is_empty() {
                        a.icon = row.icon.clone();
                    }
                }
                Some(_) => {}
                None => stats.achievements.push(row.to_achievement()),
            }
        }
    }
    stats.total = Some(stats.achievements.len());
    stats.unlocked_count = Some(stats.achievements.iter().filter(|a| a.unlocked).count());
    stats.partial = false;
}

pub(super) fn cached(game: &LibraryGame, data_dir: &Path) -> PlayerStats {
    let mut stats = PlayerStats {
        source: "GOG".into(),
        ..Default::default()
    };
    let Some(account) = gog::account(data_dir) else {
        return stats;
    };
    stats.account = account.user_id.clone();
    if let Some(db) = comet_db_for_game(game, data_dir, &account.user_id)
        && let Ok(rows) = read_comet_db(&db)
    {
        merge_comet_rows(&mut stats, &rows);
    }
    stats
}

pub(super) fn refresh(game: &LibraryGame, data_dir: &Path, stats: &mut PlayerStats) -> bool {
    if !gog::is_logged_in(data_dir) {
        return false;
    }
    let Ok(gogdl) = gog::tools::Gogdl::locate(data_dir, None) else {
        return false;
    };
    let Ok(creds) = gog::credentials(data_dir, &gogdl) else {
        return false;
    };
    stats.account = creds.user_id.clone();
    stats.source = "GOG".into();
    let Some(client) = client() else {
        return false;
    };
    let url = format!(
        "{GAMEPLAY_BASE}/clients/{}/users/{}/achievements",
        game.id, creds.user_id
    );
    let Some(doc) = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", creds.access_token))
        .header("X-Gog-Lc", "en-US")
        .send()
        .ok()
        .and_then(response)
    else {
        return false;
    };
    let Some(mut achievements) = parse_gameplay_api(&doc) else {
        return false;
    };
    // Preserve any live Comet unlocks that GOG's server hasn't ingested yet.
    for local in &stats.achievements {
        if local.unlocked
            && let Some(remote) = achievements.iter_mut().find(|a| a.id == local.id)
            && !remote.unlocked
        {
            remote.unlocked = true;
            remote.unlocked_at = local.unlocked_at;
        }
    }
    stats.achievements = achievements;
    if let Some(db) = comet_db_for_game(game, data_dir, &creds.user_id)
        && let Ok(rows) = read_comet_db(&db)
    {
        merge_comet_rows(stats, &rows);
    } else {
        stats.total = Some(stats.achievements.len());
        stats.unlocked_count = Some(stats.achievements.iter().filter(|a| a.unlocked).count());
        stats.partial = false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_comet_sqlite_and_merges_with_gog_api() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("gameplay.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE achievement (
                id INTEGER PRIMARY KEY NOT NULL,
                key TEXT UNIQUE NOT NULL,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                visible_while_locked INTEGER NOT NULL,
                unlock_time TEXT,
                image_url_locked TEXT NOT NULL,
                image_url_unlocked TEXT NOT NULL,
                changed INTEGER NOT NULL,
                rarity REAL NOT NULL,
                rarity_level_description TEXT NOT NULL,
                rarity_level_slug TEXT NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO achievement VALUES (1, 'WIN', 'Win', 'Win the game', 1, '2026-01-02T03:04:05+00:00', 'l', 'u', 0, 12.5, '', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO achievement VALUES (2, '', 'Secret', 'Shh', 0, NULL, 'l2', 'u2', 0, 1.0, '', '')",
            [],
        )
        .unwrap();

        let rows = read_comet_db(&db).unwrap();
        let mut stats = PlayerStats::default();
        merge_comet_rows(&mut stats, &rows);
        assert_eq!(stats.total, Some(2));
        assert_eq!(stats.unlocked_count, Some(1));
        assert_eq!(stats.achievements[0].id, "WIN");
        assert!(stats.achievements[0].unlocked);
        assert_eq!(stats.achievements[0].rarity, Some(12.5));
        assert!(stats.achievements[0].unlocked_at.is_some());
        assert_eq!(stats.achievements[1].id, "2");
        assert!(stats.achievements[1].hidden);
        assert!(!stats.achievements[1].unlocked);

        let api_doc = json!({
            "items": [
                {"achievement_id":"1","achievement_key":"WIN","visible":true,"name":"Win","description":"Win it",
                 "image_url_unlocked":"u","image_url_locked":"l","rarity":12.5,"date_unlocked":"2026-01-02T03:04:05+0000"},
                {"achievement_id":"2","achievement_key":"","visible":false,"name":"Secret","description":"",
                 "image_url_unlocked":"u2","image_url_locked":"l2","rarity":1.0,"date_unlocked":null}
            ]
        });
        let parsed = parse_gameplay_api(&api_doc).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].unlocked);
        assert!(parsed[1].hidden && !parsed[1].unlocked);
    }
}
