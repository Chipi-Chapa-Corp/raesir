use crate::{
    model::Report,
    steam::userdata,
    sync::{self, merge::PersonalGame},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const NAMESPACE_REL: &str = "cloudstorage/cloud-storage-namespace-1.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamCollections {
    pub favorites: BTreeSet<u32>,
    pub hidden: BTreeSet<u32>,
    pub collections: BTreeMap<String, BTreeSet<u32>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamCollectionSyncReport {
    pub accounts_synced: usize,
    pub imported_games: usize,
    pub pushed_collections: usize,
    pub steam_running: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct SteamCollectionPayload {
    id: String,
    name: String,
    #[serde(default)]
    added: Vec<u32>,
    #[serde(default)]
    removed: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter_spec: Option<Value>,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn is_steam_running() -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                if let Ok(comm) = fs::read_to_string(entry.path().join("comm"))
                    && comm.trim() == "steam"
                {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn parse_namespace_collections(text: &str) -> Result<SteamCollections, String> {
    let entries: Vec<Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = SteamCollections::default();
    for item in entries {
        let Some(pair) = item.as_array() else {
            continue;
        };
        if pair.len() != 2 {
            continue;
        }
        let Some(key) = pair[0].as_str() else {
            continue;
        };
        if !key.starts_with("user-collections.") {
            continue;
        }
        let meta = &pair[1];
        if meta.get("is_deleted").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(raw_val) = meta.get("value").and_then(Value::as_str) else {
            continue;
        };
        let Ok(payload) = serde_json::from_str::<SteamCollectionPayload>(raw_val) else {
            continue;
        };
        if payload.filter_spec.is_some() {
            continue;
        }
        let removed: BTreeSet<u32> = payload.removed.into_iter().collect();
        let active: BTreeSet<u32> = payload
            .added
            .into_iter()
            .filter(|id| !removed.contains(id))
            .collect();
        match payload.id.as_str() {
            "favorite" => out.favorites.extend(active),
            "hidden" => out.hidden.extend(active),
            _ => {
                let name = payload.name.trim();
                if !name.is_empty() && !active.is_empty() {
                    out.collections
                        .entry(name.to_owned())
                        .or_default()
                        .extend(active);
                }
            }
        }
    }
    Ok(out)
}

fn collection_slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len() + 4);
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        name.hash(&mut h);
        format!("uc-raesir-{:08x}", h.finish() as u32)
    } else {
        format!("uc-raesir-{trimmed}")
    }
}

pub fn apply_collections_to_namespace(
    existing_text: Option<&str>,
    desired: &SteamCollections,
    now_ts: u64,
) -> Result<(String, usize), String> {
    let mut entries: Vec<Value> = match existing_text {
        Some(text) if !text.trim().is_empty() => {
            serde_json::from_str(text).map_err(|e| e.to_string())?
        }
        _ => Vec::new(),
    };

    let mut existing_by_name: BTreeMap<String, (usize, String, String)> = BTreeMap::new();
    let mut index_by_key: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, item) in entries.iter().enumerate() {
        let Some(pair) = item.as_array() else {
            continue;
        };
        if pair.len() != 2 {
            continue;
        }
        let Some(key) = pair[0].as_str() else {
            continue;
        };
        index_by_key.insert(key.to_owned(), idx);
        if key.starts_with("user-collections.")
            && pair[1].get("is_deleted").and_then(Value::as_bool) != Some(true)
            && let Some(raw_val) = pair[1].get("value").and_then(Value::as_str)
            && let Ok(payload) = serde_json::from_str::<SteamCollectionPayload>(raw_val)
            && payload.filter_spec.is_none()
            && payload.id != "favorite"
            && payload.id != "hidden"
        {
            existing_by_name.insert(
                payload.name.trim().to_ascii_lowercase(),
                (idx, key.to_owned(), payload.id),
            );
        }
    }

    let mut updated_count = 0usize;

    let upsert = |entries: &mut Vec<Value>,
                  index_by_key: &mut BTreeMap<String, usize>,
                  key: &str,
                  id: &str,
                  name: &str,
                  appids: &BTreeSet<u32>,
                  updated_count: &mut usize| {
        let added: Vec<u32> = appids.iter().copied().collect();
        let payload_str = serde_json::to_string(&json!({
            "id": id,
            "name": name,
            "added": added,
            "removed": [],
        }))
        .unwrap_or_default();

        if let Some(&idx) = index_by_key.get(key) {
            let cur_val = entries[idx]
                .as_array()
                .and_then(|a| a.get(1))
                .and_then(|m| m.get("value"))
                .and_then(Value::as_str);
            let cur_deleted = entries[idx]
                .as_array()
                .and_then(|a| a.get(1))
                .and_then(|m| m.get("is_deleted"))
                .and_then(Value::as_bool)
                == Some(true);
            if cur_val == Some(payload_str.as_str()) && !cur_deleted {
                return;
            }
            let prev_ver = entries[idx]
                .as_array()
                .and_then(|a| a.get(1))
                .and_then(|m| m.get("version"))
                .and_then(Value::as_str)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let prev_ts = entries[idx]
                .as_array()
                .and_then(|a| a.get(1))
                .and_then(|m| m.get("timestamp"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            entries[idx] = json!([
                key,
                {
                    "key": key,
                    "timestamp": now_ts.max(prev_ts + 1),
                    "value": payload_str,
                    "version": (prev_ver + 1).to_string(),
                }
            ]);
            *updated_count += 1;
        } else {
            let pos = entries.len();
            entries.push(json!([
                key,
                {
                    "key": key,
                    "timestamp": now_ts,
                    "value": payload_str,
                    "version": "1",
                }
            ]));
            index_by_key.insert(key.to_owned(), pos);
            *updated_count += 1;
        }
    };

    upsert(
        &mut entries,
        &mut index_by_key,
        "user-collections.favorite",
        "favorite",
        "Favorites",
        &desired.favorites,
        &mut updated_count,
    );
    upsert(
        &mut entries,
        &mut index_by_key,
        "user-collections.hidden",
        "hidden",
        "Hidden",
        &desired.hidden,
        &mut updated_count,
    );

    for (col_name, appids) in &desired.collections {
        if appids.is_empty() {
            continue;
        }
        let lower = col_name.trim().to_ascii_lowercase();
        let (key, id) = if let Some((_, existing_key, existing_id)) = existing_by_name.get(&lower) {
            (existing_key.clone(), existing_id.clone())
        } else {
            let slug = collection_slug(col_name);
            (format!("user-collections.{slug}"), slug)
        };
        upsert(
            &mut entries,
            &mut index_by_key,
            &key,
            &id,
            col_name.trim(),
            appids,
            &mut updated_count,
        );
    }

    let serialized = serde_json::to_string(&entries).map_err(|e| e.to_string())?;
    Ok((serialized, updated_count))
}

pub fn read_steam_collections(report: &Report) -> SteamCollections {
    let mut merged = SteamCollections::default();
    for (_, config_dir) in userdata::account_configs(report) {
        let path = config_dir.join(NAMESPACE_REL);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(parsed) = parse_namespace_collections(&text) {
            merged.favorites.extend(parsed.favorites);
            merged.hidden.extend(parsed.hidden);
            for (name, ids) in parsed.collections {
                merged.collections.entry(name).or_default().extend(ids);
            }
        }
    }
    merged
}

pub fn sync_with_personal(
    data_dir: &Path,
    report: &Report,
) -> Result<SteamCollectionSyncReport, String> {
    let configs: Vec<PathBuf> = userdata::account_configs(report)
        .into_iter()
        .map(|(_, dir)| dir)
        .collect();
    if configs.is_empty() {
        return Err("No Steam account folder found for collection sync".into());
    }
    let titles_by_appid: BTreeMap<u32, String> = report
        .catalog
        .iter()
        .filter(|g| g.store == "steam")
        .filter_map(|g| Some((g.id.parse::<u32>().ok()?, g.title.clone())))
        .collect();
    sync_into_configs(data_dir, &configs, &titles_by_appid)
}

pub fn push_personal_to_steam(
    data_dir: &Path,
    report: &Report,
) -> Result<SteamCollectionSyncReport, String> {
    let configs: Vec<PathBuf> = userdata::account_configs(report)
        .into_iter()
        .map(|(_, dir)| dir)
        .collect();
    if configs.is_empty() {
        return Ok(SteamCollectionSyncReport::default());
    }
    let personal = sync::load_personal_map(data_dir);
    let desired = steam_collections_from_personal(&personal);
    let now_ts = now_unix_secs();
    let mut summary = SteamCollectionSyncReport {
        steam_running: is_steam_running(),
        ..Default::default()
    };
    for config_dir in &configs {
        let path = config_dir.join(NAMESPACE_REL);
        let existing = fs::read_to_string(&path).ok();
        let (serialized, updated) =
            apply_collections_to_namespace(existing.as_deref(), &desired, now_ts)?;
        if updated > 0 {
            write_with_backup(&path, serialized.as_bytes())?;
            summary.pushed_collections += updated;
        }
        summary.accounts_synced += 1;
    }
    Ok(summary)
}

fn steam_collections_from_personal(
    personal: &BTreeMap<String, PersonalGame>,
) -> SteamCollections {
    let mut out = SteamCollections::default();
    for pg in personal.values() {
        if pg.store != "steam" {
            continue;
        }
        let Ok(appid) = pg.id.parse::<u32>() else {
            continue;
        };
        if pg.favourite {
            out.favorites.insert(appid);
        }
        if pg.hidden {
            out.hidden.insert(appid);
        }
        for tag in &pg.tags {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                out.collections
                    .entry(trimmed.to_owned())
                    .or_default()
                    .insert(appid);
            }
        }
    }
    out
}

pub(crate) fn sync_into_configs(
    data_dir: &Path,
    config_dirs: &[PathBuf],
    titles_by_appid: &BTreeMap<u32, String>,
) -> Result<SteamCollectionSyncReport, String> {
    let mut personal = sync::load_personal_map(data_dir);
    let mut steam_merged = SteamCollections::default();
    for config_dir in config_dirs {
        let path = config_dir.join(NAMESPACE_REL);
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(parsed) = parse_namespace_collections(&text)
        {
            steam_merged.favorites.extend(parsed.favorites);
            steam_merged.hidden.extend(parsed.hidden);
            for (name, ids) in parsed.collections {
                steam_merged.collections.entry(name).or_default().extend(ids);
            }
        }
    }

    fn ensure_steam_game<'a>(
        personal: &'a mut BTreeMap<String, PersonalGame>,
        titles_by_appid: &BTreeMap<u32, String>,
        appid: u32,
    ) -> &'a mut PersonalGame {
        let key = format!("steam:{appid}");
        let entry = personal.entry(key).or_insert_with(|| PersonalGame {
            store: "steam".into(),
            id: appid.to_string(),
            title: titles_by_appid
                .get(&appid)
                .cloned()
                .unwrap_or_else(|| format!("Steam {appid}")),
            ..Default::default()
        });
        if entry.title.is_empty()
            && let Some(title) = titles_by_appid.get(&appid)
        {
            entry.title = title.clone();
        }
        entry
    }

    let mut imported_games = BTreeSet::new();

    for &appid in &steam_merged.favorites {
        let entry = ensure_steam_game(&mut personal, titles_by_appid, appid);
        if !entry.favourite {
            entry.favourite = true;
            imported_games.insert(appid);
        }
    }
    for &appid in &steam_merged.hidden {
        let entry = ensure_steam_game(&mut personal, titles_by_appid, appid);
        if !entry.hidden {
            entry.hidden = true;
            imported_games.insert(appid);
        }
    }
    for (col_name, appids) in &steam_merged.collections {
        for &appid in appids {
            let entry = ensure_steam_game(&mut personal, titles_by_appid, appid);
            if entry.tags.insert(col_name.clone()) {
                imported_games.insert(appid);
            }
        }
    }

    sync::save_personal_map(data_dir, &personal)?;

    let desired = steam_collections_from_personal(&personal);
    let now_ts = now_unix_secs();
    let mut summary = SteamCollectionSyncReport {
        accounts_synced: 0,
        imported_games: imported_games.len(),
        pushed_collections: 0,
        steam_running: is_steam_running(),
    };
    for config_dir in config_dirs {
        let path = config_dir.join(NAMESPACE_REL);
        let existing = fs::read_to_string(&path).ok();
        let (serialized, updated) =
            apply_collections_to_namespace(existing.as_deref(), &desired, now_ts)?;
        if updated > 0 {
            write_with_backup(&path, serialized.as_bytes())?;
            summary.pushed_collections += updated;
        }
        summary.accounts_synced += 1;
    }

    Ok(summary)
}

fn write_with_backup(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid cloudstorage path")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    if path.is_file() {
        let backup = path.with_extension("json.raesir.bak");
        if !backup.exists()
            && let Ok(existing) = fs::read(path)
        {
            let _ = fs::write(backup, existing);
        }
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_steam_collections_and_preserves_unrelated_entries() {
        let sample = r#"[
            ["collection-bootstrap-complete", {"key": "collection-bootstrap-complete", "timestamp": 1584897538, "value": "true", "version": "1"}],
            ["user-collections.favorite", {"key": "user-collections.favorite", "timestamp": 1700000000, "value": "{\"id\":\"favorite\",\"name\":\"Favorites\",\"added\":[620,730],\"removed\":[730]}", "version": "4"}],
            ["user-collections.uc-cozy", {"key": "user-collections.uc-cozy", "timestamp": 1700000000, "value": "{\"id\":\"uc-cozy\",\"name\":\"Cozy\",\"added\":[413150],\"removed\":[]}", "version": "2"}]
        ]"#;
        let parsed = parse_namespace_collections(sample).unwrap();
        assert_eq!(parsed.favorites, BTreeSet::from([620]));
        assert!(parsed.hidden.is_empty());
        assert_eq!(parsed.collections.get("Cozy"), Some(&BTreeSet::from([413150])));

        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let cfg_dir = dir.path().join("userdata/123/config");
        fs::create_dir_all(cfg_dir.join("cloudstorage")).unwrap();
        fs::write(cfg_dir.join(NAMESPACE_REL), sample).unwrap();

        let mut local = BTreeMap::new();
        local.insert(
            "steam:1245620".into(),
            PersonalGame {
                store: "steam".into(),
                id: "1245620".into(),
                title: "Elden Ring".into(),
                favourite: true,
                tags: BTreeSet::from(["Soulslike".into()]),
                ..Default::default()
            },
        );
        sync::save_personal_map(&data_dir, &local).unwrap();

        let titles = BTreeMap::from([(620, "Portal 2".into()), (413150, "Stardew Valley".into())]);
        let report = sync_into_configs(&data_dir, &[cfg_dir.clone()], &titles).unwrap();
        assert_eq!(report.accounts_synced, 1);
        assert_eq!(report.imported_games, 2);
        assert!(report.pushed_collections >= 2);

        let updated_personal = sync::load_personal_map(&data_dir);
        assert!(updated_personal["steam:620"].favourite);
        assert!(updated_personal["steam:413150"].tags.contains("Cozy"));

        let written = fs::read_to_string(cfg_dir.join(NAMESPACE_REL)).unwrap();
        assert!(written.contains("collection-bootstrap-complete"));
        let reparsed = parse_namespace_collections(&written).unwrap();
        assert!(reparsed.favorites.contains(&620));
        assert!(reparsed.favorites.contains(&1245620));
        assert_eq!(
            reparsed.collections.get("Soulslike"),
            Some(&BTreeSet::from([1245620]))
        );
        assert_eq!(
            reparsed.collections.get("Cozy"),
            Some(&BTreeSet::from([413150]))
        );
    }
}
