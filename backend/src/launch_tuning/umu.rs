use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, SystemTime};

pub const API_URL: &str = "https://umu.openwinecomponents.org/umu_api.php";
pub const UNKNOWN: &str = "umu-0";
const CACHE_FILE: &str = "umu_database.json";
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UmuEntry {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub umu_id: String,
    #[serde(default)]
    pub codename: Option<String>,
    #[serde(default)]
    pub store: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UmuSource {
    User,
    Store,
    SteamId,
    Title,
}

impl UmuSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "Custom",
            Self::Store => "Store ID",
            Self::SteamId => "Steam ID",
            Self::Title => "Title match",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedUmu {
    pub id: String,
    pub source: UmuSource,
    pub title: Option<String>,
}

pub fn store_code(raesir_store: &str) -> Option<&'static str> {
    match raesir_store {
        "epic" | "epic_v2" => Some("egs"),
        "gog" => Some("gog"),
        "ea" => Some("ea"),
        "ubisoft" => Some("ubisoft"),
        "amazon" => Some("amazon"),
        _ => None,
    }
}

pub fn normalize(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        format!("umu-{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn title_key(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn resolve(
    db: &[UmuEntry],
    store: &str,
    game_id: &str,
    title: &str,
    user_override: Option<&str>,
) -> Option<ResolvedUmu> {
    let title_of = |id: &str| {
        db.iter()
            .find(|e| e.umu_id == id)
            .map(|e| e.title.clone())
            .filter(|t| !t.is_empty())
    };
    if let Some(custom) = user_override.map(normalize).filter(|s| !s.is_empty()) {
        return Some(ResolvedUmu {
            title: title_of(&custom),
            id: custom,
            source: UmuSource::User,
        });
    }
    if store == "steam" && game_id.bytes().all(|b| b.is_ascii_digit()) && !game_id.is_empty() {
        let id = format!("umu-{game_id}");
        return Some(ResolvedUmu {
            title: title_of(&id),
            id,
            source: UmuSource::SteamId,
        });
    }
    if let Some(code) = store_code(store) {
        if let Some(entry) = db.iter().find(|e| {
            e.store.as_deref() == Some(code)
                && e.codename
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(game_id))
                && !e.umu_id.is_empty()
        }) {
            return Some(ResolvedUmu {
                id: entry.umu_id.clone(),
                source: UmuSource::Store,
                title: (!entry.title.is_empty()).then(|| entry.title.clone()),
            });
        }
    }
    let key = title_key(title);
    if !key.is_empty() {
        let mut ids: Vec<&str> = db
            .iter()
            .filter(|e| !e.umu_id.is_empty() && title_key(&e.title) == key)
            .map(|e| e.umu_id.as_str())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if let [id] = ids.as_slice() {
            return Some(ResolvedUmu {
                title: title_of(id),
                id: (*id).to_owned(),
                source: UmuSource::Title,
            });
        }
    }
    None
}

pub fn load_cached(cache_dir: &Path) -> Vec<UmuEntry> {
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
        .is_some_and(|age| age < MAX_AGE);
    if fresh {
        return Ok(false);
    }
    let body = crate::http::get_text(API_URL, &[])?;
    let entries: Vec<UmuEntry> = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if entries.is_empty() {
        return Err("umu database returned no entries".into());
    }
    crate::storage::write_json(&path, &entries)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_by_user_override_steam_id_store_codename_and_exact_title() {
        let db = vec![
            UmuEntry {
                title: "Control".into(),
                umu_id: "umu-870780".into(),
                codename: Some("Calluna".into()),
                store: Some("egs".into()),
            },
            UmuEntry {
                title: "DOOM: The Dark Ages".into(),
                umu_id: "umu-3017860".into(),
                codename: None,
                store: None,
            },
        ];

        let user = resolve(&db, "epic", "Calluna", "Control", Some("12345")).unwrap();
        assert_eq!(user.id, "umu-12345");
        assert_eq!(user.source, UmuSource::User);

        let steam = resolve(&db, "steam", "870780", "Control", None).unwrap();
        assert_eq!(steam.id, "umu-870780");
        assert_eq!(steam.source, UmuSource::SteamId);

        let store = resolve(&db, "epic", "calluna", "Something Else", None).unwrap();
        assert_eq!(store.id, "umu-870780");
        assert_eq!(store.source, UmuSource::Store);

        let title = resolve(&db, "xbox", "9NTEST", "Doom - The Dark Ages", None).unwrap();
        assert_eq!(title.id, "umu-3017860");
        assert_eq!(title.source, UmuSource::Title);
    }
}
