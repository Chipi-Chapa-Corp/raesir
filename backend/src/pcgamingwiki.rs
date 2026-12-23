use crate::{catalog, http, model::LibraryGame, storage, util};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;
const API_URL: &str = "https://www.pcgamingwiki.com/w/api.php";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcgwSummary {
    pub page_title: String,
    pub url: String,
    pub ultrawide: Option<String>,
    pub hdr: Option<String>,
    pub high_fps: Option<String>,
    pub controller: Option<String>,
    pub full_controller: Option<String>,
    pub borderless: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedPcgw {
    fetched_at: u64,
    summary: Option<PcgwSummary>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn cache_path(cache_dir: &Path, key: &str) -> PathBuf {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    cache_dir.join("pcgw").join(format!("{:016x}.json", h.finish()))
}

pub fn cached_summary(cache_dir: &Path, game: &LibraryGame) -> Option<Option<PcgwSummary>> {
    let path = cache_path(cache_dir, &game.key);
    let cached: CachedPcgw = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())?;
    (now_secs().saturating_sub(cached.fetched_at) < CACHE_TTL_SECS).then_some(cached.summary)
}

pub fn direct_search_url(title: &str) -> String {
    format!(
        "https://www.pcgamingwiki.com/w/index.php?search={}",
        catalog::encode(title)
    )
}

pub fn fetch_summary(cache_dir: &Path, game: &LibraryGame) -> Result<Option<PcgwSummary>, String> {
    if let Some(hit) = cached_summary(cache_dir, game) {
        return Ok(hit);
    }
    if http::network_disabled() {
        return Ok(None);
    }
    let steam_appid = game
        .metadata_steam_appid
        .or_else(|| (game.store == "steam").then(|| game.id.parse::<u32>().ok()).flatten());
    let summary = fetch_remote(steam_appid, &game.title)?;
    let _ = storage::write_json(
        &cache_path(cache_dir, &game.key),
        &CachedPcgw {
            fetched_at: now_secs(),
            summary: summary.clone(),
        },
    );
    Ok(summary)
}

fn fetch_remote(steam_appid: Option<u32>, title: &str) -> Result<Option<PcgwSummary>, String> {
    let client = http::https_only()?;
    let page_name = if let Some(appid) = steam_appid {
        lookup_page_by_steam_id(client, appid).ok().flatten()
    } else {
        None
    }
    .or_else(|| lookup_page_by_title(client, title).ok().flatten());

    let Some(page_name) = page_name else {
        return Ok(None);
    };

    let escaped = page_name.replace('\'', "''");
    let query_url = format!(
        "{API_URL}?action=cargoquery&format=json&tables=Video,Input&join_on=Video._pageID=Input._pageID&fields=Video._pageName=Page,Video.Ultrawide,Video.HDR,Video.High_frame_rate,Video.Borderless_fullscreen_windowed,Input.Controller_support,Input.Full_controller_support&where=Video._pageName='{}'&limit=1",
        catalog::encode(&escaped)
    );
    let page_url = format!(
        "https://www.pcgamingwiki.com/wiki/{}",
        catalog::encode(&page_name.replace(' ', "_"))
    );
    let resp = client
        .get(&query_url)
        .timeout(Duration::from_secs(8))
        .send()
        .and_then(|r| r.error_for_status());
    if let Ok(r) = resp
        && let Ok(Some(bytes)) = util::read_limited(r, MAX_BODY_BYTES)
        && let Some(parsed) = parse_cargo_summary(&bytes, &page_name, &page_url)
    {
        return Ok(Some(parsed));
    }

    Ok(Some(PcgwSummary {
        page_title: page_name,
        url: page_url,
        ..Default::default()
    }))
}

fn lookup_page_by_steam_id(
    client: &reqwest::blocking::Client,
    appid: u32,
) -> Result<Option<String>, String> {
    let url = format!(
        "{API_URL}?action=cargoquery&format=json&tables=Infobox_game&fields=Infobox_game._pageName=Page&where=Infobox_game.Steam_AppID%20HOLDS%20'{appid}'&limit=1"
    );
    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(8))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let bytes = util::read_limited(resp, MAX_BODY_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or("PCGW response too large")?;
    let val: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Ok(val
        .pointer("/cargoquery/0/title/Page")
        .and_then(Value::as_str)
        .map(str::to_owned))
}

fn lookup_page_by_title(
    client: &reqwest::blocking::Client,
    title: &str,
) -> Result<Option<String>, String> {
    let url = format!(
        "{API_URL}?action=opensearch&format=json&limit=1&search={}",
        catalog::encode(title)
    );
    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(8))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let bytes = util::read_limited(resp, MAX_BODY_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or("PCGW response too large")?;
    let val: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Ok(val
        .as_array()
        .and_then(|a| a.get(1))
        .and_then(Value::as_array)
        .and_then(|titles| titles.first())
        .and_then(Value::as_str)
        .map(str::to_owned))
}

fn clean_flag(v: Option<&str>) -> Option<String> {
    let s = v?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("unknown") || s.eq_ignore_ascii_case("n/a") {
        return None;
    }
    Some(s.to_owned())
}

pub fn parse_cargo_summary(bytes: &[u8], page_name: &str, page_url: &str) -> Option<PcgwSummary> {
    let val: Value = serde_json::from_slice(bytes).ok()?;
    let row = val.pointer("/cargoquery/0/title")?;
    Some(PcgwSummary {
        page_title: row
            .get("Page")
            .and_then(Value::as_str)
            .unwrap_or(page_name)
            .to_owned(),
        url: page_url.to_owned(),
        ultrawide: clean_flag(row.get("Ultrawide").and_then(Value::as_str)),
        hdr: clean_flag(row.get("HDR").and_then(Value::as_str)),
        high_fps: clean_flag(row.get("High frame rate").and_then(Value::as_str)),
        controller: clean_flag(row.get("Controller support").and_then(Value::as_str)),
        full_controller: clean_flag(row.get("Full controller support").and_then(Value::as_str)),
        borderless: clean_flag(
            row.get("Borderless fullscreen windowed")
                .and_then(Value::as_str),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pcgw_cargo_technical_summary() {
        let raw = br#"{
            "cargoquery": [{
                "title": {
                    "Page": "Elden Ring",
                    "Ultrawide": "false",
                    "HDR": "true",
                    "High frame rate": "limited",
                    "Borderless fullscreen windowed": "true",
                    "Controller support": "true",
                    "Full controller support": "true"
                }
            }]
        }"#;
        let parsed =
            parse_cargo_summary(raw, "Elden Ring", "https://www.pcgamingwiki.com/wiki/Elden_Ring")
                .unwrap();
        assert_eq!(parsed.page_title, "Elden Ring");
        assert_eq!(parsed.hdr.as_deref(), Some("true"));
        assert_eq!(parsed.ultrawide.as_deref(), Some("false"));
        assert_eq!(parsed.high_fps.as_deref(), Some("limited"));
        assert_eq!(parsed.full_controller.as_deref(), Some("true"));
    }
}
