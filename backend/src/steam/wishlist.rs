use crate::{http, model::Report, steam::userdata, storage, util};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const CACHE_FILE: &str = "steam-wishlist.json";
const CACHE_TTL_SECS: u64 = 2 * 60 * 60;
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct WishlistCache {
    steam_id: String,
    fetched_at: u64,
    appids: Vec<u32>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn cached_wishlist(cache_dir: &Path) -> BTreeSet<u32> {
    fs::read_to_string(cache_dir.join(CACHE_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<WishlistCache>(&s).ok())
        .map(|c| c.appids.into_iter().collect())
        .unwrap_or_default()
}

pub fn load_or_fetch(cache_dir: &Path, report: Option<&Report>) -> BTreeSet<u32> {
    let steam_id = report.and_then(|r| {
        r.owned_account
            .clone()
            .or_else(|| userdata::account_configs(r).into_iter().next().map(|(id, _)| id))
    });
    let cache_path = cache_dir.join(CACHE_FILE);
    let existing = fs::read_to_string(&cache_path)
        .ok()
        .and_then(|s| serde_json::from_str::<WishlistCache>(&s).ok());
    let now = now_secs();
    if let Some(cache) = &existing
        && (steam_id.is_none() || steam_id.as_deref() == Some(cache.steam_id.as_str()))
        && now.saturating_sub(cache.fetched_at) < CACHE_TTL_SECS
    {
        return cache.appids.iter().copied().collect();
    }
    let Some(steam_id) = steam_id else {
        return existing
            .map(|c| c.appids.into_iter().collect())
            .unwrap_or_default();
    };
    if http::network_disabled() {
        return existing
            .map(|c| c.appids.into_iter().collect())
            .unwrap_or_default();
    }
    match fetch_wishlist_for(&steam_id) {
        Ok(ids) => {
            let cache = WishlistCache {
                steam_id,
                fetched_at: now,
                appids: ids.iter().copied().collect(),
            };
            let _ = storage::write_json(&cache_path, &cache);
            ids
        }
        Err(_) => existing
            .map(|c| c.appids.into_iter().collect())
            .unwrap_or_default(),
    }
}

fn fetch_wishlist_for(steam_id: &str) -> Result<BTreeSet<u32>, String> {
    let client = http::https_only()?;
    let primary_url = format!(
        "https://api.steampowered.com/IWishlistService/GetWishlist/v1/?steamid={steam_id}"
    );
    if let Ok(resp) = client
        .get(&primary_url)
        .timeout(Duration::from_secs(8))
        .send()
        .and_then(|r| r.error_for_status())
        && let Ok(Some(bytes)) = util::read_limited(resp, MAX_BODY_BYTES)
        && let Ok(parsed) = parse_iwishlist_json(&bytes)
        && !parsed.is_empty()
    {
        return Ok(parsed);
    }

    let fallback_url =
        format!("https://store.steampowered.com/wishlist/profiles/{steam_id}/wishlistdata/?p=0");
    let resp = client
        .get(&fallback_url)
        .timeout(Duration::from_secs(8))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let bytes = util::read_limited(resp, MAX_BODY_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or("Wishlist response too large")?;
    parse_legacy_wishlist_json(&bytes)
}

pub fn parse_iwishlist_json(bytes: &[u8]) -> Result<BTreeSet<u32>, String> {
    let val: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut out = BTreeSet::new();
    if let Some(items) = val.pointer("/response/items").and_then(Value::as_array) {
        for item in items {
            if let Some(id) = item
                .get("appid")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
            {
                out.insert(id);
            }
        }
    }
    Ok(out)
}

pub fn parse_legacy_wishlist_json(bytes: &[u8]) -> Result<BTreeSet<u32>, String> {
    let val: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut out = BTreeSet::new();
    if let Some(map) = val.as_object() {
        for key in map.keys() {
            if let Ok(id) = key.parse::<u32>() {
                out.insert(id);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modern_and_legacy_steam_wishlist_payloads() {
        let modern = br#"{"response":{"items":[{"appid":1245620,"priority":1},{"appid":1091500,"priority":2}]}}"#;
        assert_eq!(
            parse_iwishlist_json(modern).unwrap(),
            BTreeSet::from([1091500, 1245620])
        );
        let legacy = br#"{"367520":{"name":"Hollow Knight"},"1145360":{"name":"Hades"}}"#;
        assert_eq!(
            parse_legacy_wishlist_json(legacy).unwrap(),
            BTreeSet::from([367520, 1145360])
        );
    }
}
