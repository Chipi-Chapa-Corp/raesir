use crate::{catalog, hltb::HltbOverride, model::*, storage, util};
use reqwest::blocking::Client;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const SETTINGS_FILE: &str = "game-settings.json";
const COVERS_DIR: &str = "custom-covers";
const MAX_COVER_BYTES: u64 = 12 * 1024 * 1024;
const MAX_API_BYTES: u64 = 4 * 1024 * 1024;
const SGDB_BASE: &str = "https://www.steamgriddb.com/api/v2";
const LAUNCHBOX_BASE: &str = "https://gamesdb.launchbox-app.com";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launchbox_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launchbox_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hltb: Option<HltbOverride>,
}

impl GameOverride {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.cover_path.is_none()
            && self.steam_app_id.is_none()
            && self.launchbox_url.is_none()
            && self.launchbox_title.is_none()
            && self.hltb.is_none()
    }

    pub fn normalize(&mut self) {
        self.title = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.cover_path = self
            .cover_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.steam_app_id = self.steam_app_id.filter(|&id| id > 0);
        self.launchbox_url = self
            .launchbox_url
            .as_deref()
            .and_then(normalize_launchbox_path);
        if self.launchbox_url.is_none() {
            self.launchbox_title = None;
        } else {
            self.launchbox_title = self
                .launchbox_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
        }
        if matches!(self.hltb, Some(HltbOverride::Game { id: 0 })) {
            self.hltb = None;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSettingsFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steamgriddb_api_key: Option<String>,
    #[serde(default)]
    pub games: BTreeMap<String, GameOverride>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverSource {
    SteamGridDb,
    LaunchBox,
}

impl CoverSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::SteamGridDb => "SteamGridDB",
            Self::LaunchBox => "LaunchBox",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverCandidate {
    pub source: CoverSource,
    pub title: String,
    pub thumb_url: String,
    pub image_url: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchBoxMatch {
    pub path: String,
    pub title: String,
    pub steam_app_id: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamMatch {
    pub app_id: u32,
    pub name: String,
}

pub fn normalize_launchbox_path(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("/games/details/") {
        return Some(trimmed.split(['?', '#']).next()?.to_owned());
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() == "https"
        && matches!(
            parsed.host_str(),
            Some("gamesdb.launchbox-app.com" | "gamesdb.launchbox.gg")
        )
        && parsed.path().starts_with("/games/details/")
    {
        return Some(parsed.path().to_owned());
    }
    None
}

pub fn parse_steam_app_id(input: &str) -> Option<u32> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return trimmed.parse::<u32>().ok().filter(|&id| id > 0);
    }
    let lower = trimmed.to_ascii_lowercase();
    if ["store.steampowered.com", "steamcommunity.com", "steamdb.info"]
        .iter()
        .any(|host| lower.contains(host))
        && let Some((_, rest)) = lower.split_once("/app/")
    {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        return digits.parse::<u32>().ok().filter(|&id| id > 0);
    }
    None
}

pub fn load(data_dir: &Path) -> GameSettingsFile {
    let path = data_dir.join(SETTINGS_FILE);
    let mut file = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<GameSettingsFile>(&bytes).ok())
        .unwrap_or_default();
    file.steamgriddb_api_key = file
        .steamgriddb_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    file.games.retain(|_, entry| {
        entry.normalize();
        if let Some(cover) = &entry.cover_path
            && !Path::new(cover).is_file()
        {
            entry.cover_path = None;
        }
        !entry.is_empty()
    });
    file
}

pub fn save(data_dir: &Path, settings: &GameSettingsFile) -> Result<(), String> {
    let mut cleaned = settings.clone();
    cleaned.steamgriddb_api_key = cleaned
        .steamgriddb_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    cleaned.games.retain(|_, entry| {
        entry.normalize();
        !entry.is_empty()
    });
    storage::write_json(&data_dir.join(SETTINGS_FILE), &cleaned)
}

pub fn steamgriddb_api_key(data_dir: &Path) -> Option<String> {
    load(data_dir)
        .steamgriddb_api_key
        .or_else(|| {
            std::env::var("STEAMGRIDDB_API_KEY")
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        })
}

pub fn set_steamgriddb_api_key(data_dir: &Path, key: Option<String>) -> Result<(), String> {
    let mut file = load(data_dir);
    file.steamgriddb_api_key = key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    save(data_dir, &file)
}

pub fn get(data_dir: &Path, game_key: &str) -> GameOverride {
    load(data_dir)
        .games
        .remove(game_key)
        .unwrap_or_default()
}

pub fn update(
    data_dir: &Path,
    game_key: &str,
    mutate: impl FnOnce(&mut GameOverride),
) -> Result<GameOverride, String> {
    let mut file = load(data_dir);
    let mut entry = file.games.remove(game_key).unwrap_or_default();
    let old_cover = entry.cover_path.clone();
    mutate(&mut entry);
    entry.normalize();
    if old_cover != entry.cover_path
        && let Some(old) = old_cover
    {
        remove_managed_cover(data_dir, &old);
    }
    let result = entry.clone();
    if !entry.is_empty() {
        file.games.insert(game_key.to_owned(), entry);
    }
    save(data_dir, &file)?;
    Ok(result)
}

pub fn apply_to_game(game: &mut LibraryGame, entry: &GameOverride) {
    if let Some(title) = &entry.title {
        game.title = title.clone();
    }
    if let Some(cover) = &entry.cover_path
        && Path::new(cover).is_file()
    {
        game.cover = Some(cover.clone());
    }
    game.metadata_steam_appid = entry.steam_app_id;
    game.metadata_launchbox_url = entry.launchbox_url.clone();
}

pub fn apply_to_report(report: &mut Report, settings: &GameSettingsFile) {
    for game in &mut report.catalog {
        if let Some(entry) = settings.games.get(&game.key) {
            apply_to_game(game, entry);
        } else {
            game.metadata_steam_appid = None;
            game.metadata_launchbox_url = None;
        }
    }
}

fn covers_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(COVERS_DIR)
}

fn remove_managed_cover(data_dir: &Path, path: &str) {
    let root = covers_dir(data_dir);
    let target = Path::new(path);
    if target.starts_with(&root) && target.is_file() {
        let _ = fs::remove_file(target);
    }
}

fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > MAX_COVER_BYTES as usize {
        return None;
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.get(4..12) == Some(b"ftypavif") || bytes.get(4..12) == Some(b"ftypavis") {
        Some("avif")
    } else {
        None
    }
}

fn store_cover_bytes(
    data_dir: &Path,
    game_key: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let ext = sniff_image_ext(bytes).ok_or("Unsupported or invalid image file")?;
    let dir = covers_dir(data_dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut hasher = DefaultHasher::new();
    game_key.hash(&mut hasher);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let dest = dir.join(format!("{:016x}-{now_ms}.{ext}", hasher.finish()));
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist(&dest).map_err(|e| e.to_string())?;
    let dest_str = dest.to_string_lossy().into_owned();
    update(data_dir, game_key, |entry| {
        entry.cover_path = Some(dest_str.clone());
    })?;
    Ok(dest_str)
}

pub fn import_local_cover(
    data_dir: &Path,
    game_key: &str,
    source: &Path,
) -> Result<String, String> {
    if !source.is_file() {
        return Err(format!("Image not found: {}", source.display()));
    }
    let mut bytes = Vec::new();
    fs::File::open(source)
        .map_err(|e| e.to_string())?
        .take(MAX_COVER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_COVER_BYTES {
        return Err("Image file is too large (max 12 MB)".into());
    }
    store_cover_bytes(data_dir, game_key, &bytes)
}

pub fn import_remote_cover(
    data_dir: &Path,
    game_key: &str,
    url: &str,
) -> Result<String, String> {
    if crate::http::network_disabled() {
        return Err("Networking is disabled".into());
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| "Invalid cover URL")?;
    if parsed.scheme() != "https"
        || parsed
            .host_str()
            .is_none_or(|h| h == "localhost" || h.parse::<std::net::IpAddr>().is_ok())
    {
        return Err("Unsupported cover URL".into());
    }
    import_remote_cover_from(data_dir, game_key, http()?, url)
}

fn import_remote_cover_from(
    data_dir: &Path,
    game_key: &str,
    client: &Client,
    url: &str,
) -> Result<String, String> {
    let response = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not download cover: {e}"))?;
    let bytes = util::read_limited(response, MAX_COVER_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or("Cover image is too large")?;
    store_cover_bytes(data_dir, game_key, &bytes)
}

pub fn reset_cover(data_dir: &Path, game_key: &str) -> Result<GameOverride, String> {
    update(data_dir, game_key, |entry| {
        entry.cover_path = None;
    })
}

fn http() -> Result<&'static Client, String> {
    static HTTP: crate::http::Shared =
        LazyLock::new(|| crate::http::build(Client::builder(), Duration::from_secs(12)));
    crate::http::shared(&HTTP)
}

fn get_json(client: &Client, url: &str, bearer: Option<&str>) -> Result<Value, String> {
    let mut request = client.get(url);
    if let Some(token) = bearer {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let response = request
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| {
            format!(
                "Metadata service unavailable ({})",
                e.status()
                    .map(|s| s.as_u16().to_string())
                    .unwrap_or_else(|| "connection error".into())
            )
        })?;
    let bytes = util::read_limited(response, MAX_API_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or("Metadata response too large")?;
    serde_json::from_slice(&bytes).map_err(|_| "Metadata service returned invalid JSON".into())
}

fn get_html(client: &Client, url: &str) -> Result<String, String> {
    let response = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not load page: {e}"))?;
    let bytes = util::read_limited(response, MAX_API_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or("Page is too large")?;
    String::from_utf8(bytes).map_err(|_| "Page contained invalid UTF-8".into())
}

pub fn search_steamgriddb_covers(
    api_key: &str,
    query: &str,
    steam_app_id: Option<u32>,
) -> Result<Vec<CoverCandidate>, String> {
    if crate::http::network_disabled() {
        return Err("Networking is disabled".into());
    }
    search_steamgriddb_covers_at(http()?, SGDB_BASE, api_key, query, steam_app_id)
}

fn search_steamgriddb_covers_at(
    client: &Client,
    base: &str,
    api_key: &str,
    query: &str,
    steam_app_id: Option<u32>,
) -> Result<Vec<CoverCandidate>, String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("Enter a SteamGridDB API key to search SteamGridDB covers.".into());
    }
    let base = base.trim_end_matches('/');
    let mut sgdb_game: Option<(i64, String)> = None;
    if let Some(appid) = steam_app_id.filter(|&id| id > 0)
        && let Ok(body) = get_json(client, &format!("{base}/games/steam/{appid}"), Some(key))
        && body["success"].as_bool() == Some(true)
        && let Some(id) = body.pointer("/data/id").and_then(Value::as_i64)
    {
        let name = body
            .pointer("/data/name")
            .and_then(Value::as_str)
            .unwrap_or(query)
            .to_owned();
        sgdb_game = Some((id, name));
    }
    if sgdb_game.is_none() {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let body = get_json(
            client,
            &format!("{base}/search/autocomplete/{}", catalog::encode(trimmed)),
            Some(key),
        )?;
        if body["success"].as_bool() != Some(true) {
            return Err("SteamGridDB rejected the API key or request.".into());
        }
        if let Some(first) = body["data"].as_array().and_then(|a| a.first())
            && let Some(id) = first["id"].as_i64()
        {
            let name = first["name"].as_str().unwrap_or(trimmed).to_owned();
            sgdb_game = Some((id, name));
        }
    }
    let Some((game_id, game_name)) = sgdb_game else {
        return Ok(Vec::new());
    };
    let grids = get_json(
        client,
        &format!(
            "{base}/grids/game/{game_id}?dimensions=600x900,342x482,660x930&types=static&nsfw=false"
        ),
        Some(key),
    )?;
    if grids["success"].as_bool() != Some(true) {
        return Err("SteamGridDB grids lookup failed.".into());
    }
    Ok(parse_steamgriddb_grids(&grids, &game_name))
}

fn parse_steamgriddb_grids(body: &Value, game_name: &str) -> Vec<CoverCandidate> {
    body.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let image_url = item
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))?
                .to_owned();
            let thumb_url = item
                .get("thumb")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                .unwrap_or(&image_url)
                .to_owned();
            let width = item.get("width").and_then(Value::as_u64).unwrap_or(600) as u32;
            let height = item.get("height").and_then(Value::as_u64).unwrap_or(900) as u32;
            Some(CoverCandidate {
                source: CoverSource::SteamGridDb,
                title: game_name.to_owned(),
                thumb_url,
                image_url,
                width,
                height,
            })
        })
        .take(24)
        .collect()
}

pub fn parse_launchbox_search(html: &str) -> Vec<LaunchBoxMatch> {
    let doc = Html::parse_document(html);
    let links = Selector::parse("#cardsContainer a[href^='/games/details/']").unwrap();
    let heading = Selector::parse("h3").unwrap();
    let icons = Selector::parse("img[onclick]").unwrap();
    let mut matches = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for link in doc.select(&links) {
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let Some(path) = normalize_launchbox_path(href) else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let title = link
            .select(&heading)
            .next()
            .map(|h| h.text().collect::<String>().trim().to_owned())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| path.clone());
        let steam_app_id = link.select(&icons).find_map(|img| {
            img.value().attr("onclick")?.split(['\'', '"']).find_map(parse_steam_app_id)
        });
        matches.push(LaunchBoxMatch {
            path,
            title,
            steam_app_id,
        });
    }
    matches
}

pub fn parse_launchbox_covers(html: &str, game_title: &str) -> Vec<CoverCandidate> {
    let doc = Html::parse_document(html);
    let selector = Selector::parse("img[alt][src]").unwrap();
    let mut scored: Vec<(u32, CoverCandidate)> = doc
        .select(&selector)
        .filter_map(|img| {
            let alt = img.value().attr("alt")?;
            let is_front = alt.contains(" - Box - Front");
            let is_box = is_front || alt.contains(" - Fanart - Box - Front");
            if !is_box {
                return None;
            }
            let dimensions = alt.rsplit_once(" - ")?.1;
            let (w, h) = dimensions.split_once('x')?;
            let width = w.trim().parse::<u32>().ok()?;
            let height = h.trim().parse::<u32>().ok()?;
            if !(200..=10_000).contains(&width) || height <= width || height > width * 2 {
                return None;
            }
            let url = img.value().attr("src")?;
            let parsed = reqwest::Url::parse(url).ok()?;
            if parsed.scheme() != "https"
                || !matches!(
                    parsed.host_str(),
                    Some("images.launchbox-app.com" | "gamesdb-images.launchbox.gg")
                )
            {
                return None;
            }
            let ratio_error = (width * 3).abs_diff(height * 2) * 1000 / height
                + if is_front { 0 } else { 500 };
            Some((
                ratio_error,
                CoverCandidate {
                    source: CoverSource::LaunchBox,
                    title: game_title.to_owned(),
                    thumb_url: url.to_owned(),
                    image_url: url.to_owned(),
                    width,
                    height,
                },
            ))
        })
        .collect();
    scored.sort_by_key(|(score, _)| *score);
    let mut seen = std::collections::HashSet::new();
    scored
        .into_iter()
        .map(|(_, candidate)| candidate)
        .filter(|c| seen.insert(c.image_url.clone()))
        .take(18)
        .collect()
}

pub fn search_launchbox_games(query: &str) -> Result<Vec<LaunchBoxMatch>, String> {
    if crate::http::network_disabled() {
        return Err("Networking is disabled".into());
    }
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let html = get_html(
        http()?,
        &format!("{LAUNCHBOX_BASE}/games/results/{}%7C1", catalog::encode(trimmed)),
    )?;
    Ok(parse_launchbox_search(&html).into_iter().take(12).collect())
}

pub fn search_launchbox_covers(
    query: &str,
    pinned_path: Option<&str>,
) -> Result<Vec<CoverCandidate>, String> {
    if crate::http::network_disabled() {
        return Err("Networking is disabled".into());
    }
    let client = http()?;
    let mut covers = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(path) = pinned_path.and_then(normalize_launchbox_path)
        && let Ok(html) = get_html(client, &format!("{LAUNCHBOX_BASE}{path}"))
    {
        for cover in parse_launchbox_covers(&html, query) {
            if seen.insert(cover.image_url.clone()) {
                covers.push(cover);
            }
        }
    }
    if covers.is_empty() {
        let games = search_launchbox_games(query)?;
        for game in games.into_iter().take(3) {
            if let Ok(html) = get_html(client, &format!("{LAUNCHBOX_BASE}{}", game.path)) {
                for cover in parse_launchbox_covers(&html, &game.title) {
                    if seen.insert(cover.image_url.clone()) {
                        covers.push(cover);
                    }
                }
            }
            if covers.len() >= 12 {
                break;
            }
        }
    }
    Ok(covers)
}

pub fn search_steam_matches(query: &str) -> Result<Vec<SteamMatch>, String> {
    if crate::http::network_disabled() {
        return Err("Networking is disabled".into());
    }
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(id) = parse_steam_app_id(trimmed) {
        if let Ok(data) = crate::details::steam_product(http()?, &id.to_string())
            && let Some(name) = data.get("name").and_then(Value::as_str)
        {
            return Ok(vec![SteamMatch {
                app_id: id,
                name: name.to_owned(),
            }]);
        }
        return Ok(vec![SteamMatch {
            app_id: id,
            name: format!("Steam App {id}"),
        }]);
    }
    let value = crate::details::steam_store_search(http()?, trimmed)?;
    let mut seen = std::collections::HashSet::new();
    Ok(value
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| {
            row.get("type")
                .and_then(Value::as_str)
                .is_none_or(|t| t.is_empty() || t == "app")
        })
        .filter_map(|row| {
            let app_id = u32::try_from(row.get("id")?.as_u64()?).ok()?;
            let name = row.get("name")?.as_str()?.trim().to_owned();
            (app_id > 0 && !name.is_empty() && seen.insert(app_id))
                .then_some(SteamMatch { app_id, name })
        })
        .take(10)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn sample_png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&[0u8; 64]);
        bytes
    }

    #[test]
    fn overrides_round_trip_apply_to_report_and_clean_empty_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cover_src = dir.path().join("source.png");
        fs::write(&cover_src, sample_png()).unwrap();

        let saved_cover = import_local_cover(dir.path(), "epic:abc", &cover_src).unwrap();
        assert!(Path::new(&saved_cover).is_file());
        assert!(Path::new(&saved_cover).starts_with(dir.path().join(COVERS_DIR)));

        let updated = update(dir.path(), "epic:abc", |entry| {
            entry.title = Some("  Control Ultimate  ".into());
            entry.steam_app_id = Some(870780);
            entry.launchbox_url =
                Some("https://gamesdb.launchbox-app.com/games/details/12345-control".into());
            entry.launchbox_title = Some("Control".into());
            entry.hltb = Some(HltbOverride::Game { id: 57507 });
        })
        .unwrap();
        assert_eq!(updated.title.as_deref(), Some("Control Ultimate"));
        assert_eq!(updated.steam_app_id, Some(870780));
        assert_eq!(
            updated.launchbox_url.as_deref(),
            Some("/games/details/12345-control")
        );

        let settings = load(dir.path());
        let mut game = catalog::entry("epic", "abc", "Control", vec![], "epic");
        let mut report = Report {
            host_os: Os::Linux,
            games: vec![],
            libraries: vec![],
            volumes: vec![],
            linux_systems: vec![],
            warnings: vec![],
            owned_account: None,
            owned_source: String::new(),
            epic: EpicReport::default(),
            ea: EaReport::default(),
            catalog: vec![game.clone()],
            scanned_at: 0,
        };
        apply_to_report(&mut report, &settings);
        assert_eq!(report.catalog[0].title, "Control Ultimate");
        assert_eq!(report.catalog[0].cover.as_deref(), Some(saved_cover.as_str()));
        assert_eq!(report.catalog[0].metadata_steam_appid, Some(870780));
        assert_eq!(
            report.catalog[0].metadata_launchbox_url.as_deref(),
            Some("/games/details/12345-control")
        );

        // Replacing the cover removes the old managed file.
        std::thread::sleep(Duration::from_millis(5));
        let second_cover = import_local_cover(dir.path(), "epic:abc", &cover_src).unwrap();
        assert_ne!(saved_cover, second_cover);
        assert!(!Path::new(&saved_cover).exists());
        assert!(Path::new(&second_cover).exists());

        // Resetting cover deletes the managed file and clears cover_path.
        reset_cover(dir.path(), "epic:abc").unwrap();
        assert!(!Path::new(&second_cover).exists());
        assert!(get(dir.path(), "epic:abc").cover_path.is_none());

        // Clearing all remaining overrides drops the game entry cleanly.
        update(dir.path(), "epic:abc", |entry| *entry = GameOverride::default()).unwrap();
        assert!(load(dir.path()).games.is_empty());

        game.metadata_steam_appid = Some(1);
        apply_to_game(&mut game, &GameOverride::default());
        assert!(game.metadata_steam_appid.is_none());
    }

    #[test]
    fn rejects_invalid_local_cover_and_parses_steam_and_launchbox_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("notes.txt");
        fs::write(&bad, b"not an image").unwrap();
        assert!(import_local_cover(dir.path(), "steam:1", &bad).is_err());

        assert_eq!(parse_steam_app_id("620"), Some(620));
        assert_eq!(
            parse_steam_app_id("https://store.steampowered.com/app/620/Portal_2/"),
            Some(620)
        );
        assert_eq!(parse_steam_app_id("https://steamdb.info/app/1245620/"), Some(1245620));
        assert_eq!(parse_steam_app_id("0"), None);
        assert_eq!(parse_steam_app_id("Portal 2"), None);

        assert_eq!(
            normalize_launchbox_path("/games/details/49766-ark?tab=images").as_deref(),
            Some("/games/details/49766-ark")
        );
        assert_eq!(
            normalize_launchbox_path("https://gamesdb.launchbox.gg/games/details/49766-ark")
                .as_deref(),
            Some("/games/details/49766-ark")
        );
        assert!(normalize_launchbox_path("https://evil.example/games/details/1").is_none());
    }

    #[test]
    fn parses_launchbox_search_and_cover_pages() {
        let search_html = r#"<div id="cardsContainer">
            <a href="/games/details/49766-ark"><h3>ARK: Survival</h3><img onclick="window.open('https://store.steampowered.com/app/346110')"></a>
            <a href="/games/details/55555-ark-2"><h3>ARK 2</h3></a>
            </div>"#;
        let matches = parse_launchbox_search(search_html);
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].path, "/games/details/49766-ark");
        assert_eq!(matches[0].steam_app_id, Some(346110));
        assert_eq!(matches[1].steam_app_id, None);

        let detail_html = r#"
            <img alt="ARK - Banner (World) - 600x900" src="https://images.launchbox-app.com/banner.jpg">
            <img alt="ARK - Box - Front (World) - 647x920" src="https://images.launchbox-app.com/world.jpg">
            <img alt="ARK - Box - Front (North America) - 600x900" src="https://gamesdb-images.launchbox.gg/na.png">
            <img alt="ARK - Box - Front (Bad) - 600x900" src="https://untrusted.example/cover.png">
        "#;
        let covers = parse_launchbox_covers(detail_html, "ARK");
        assert_eq!(covers.len(), 2);
        assert_eq!(covers[0].image_url, "https://gamesdb-images.launchbox.gg/na.png");
        assert_eq!(covers[1].image_url, "https://images.launchbox-app.com/world.jpg");
    }

    #[test]
    fn steamgriddb_search_uses_bearer_auth_and_returns_portrait_grids() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut req = Vec::new();
                let mut b = [0u8; 1];
                while !req.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut b).unwrap();
                    req.push(b[0]);
                }
                let text = String::from_utf8_lossy(&req);
                assert!(text.contains("authorization: Bearer test-key") || text.contains("Authorization: Bearer test-key"));
                let body = if text.starts_with("GET /games/steam/620 ") {
                    r#"{"success":true,"data":{"id":524,"name":"Portal 2"}}"#
                } else {
                    r#"{"success":true,"data":[{"url":"https://cdn2.steamgriddb.com/grid/1.png","thumb":"https://cdn2.steamgriddb.com/thumb/1.jpg","width":600,"height":900}]}"#
                };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        let client = Client::builder().build().unwrap();
        let covers =
            search_steamgriddb_covers_at(&client, &base, "test-key", "Portal 2", Some(620))
                .unwrap();
        assert_eq!(covers.len(), 1);
        assert_eq!(covers[0].source, CoverSource::SteamGridDb);
        assert_eq!(covers[0].title, "Portal 2");
        assert_eq!(covers[0].image_url, "https://cdn2.steamgriddb.com/grid/1.png");
        assert_eq!(covers[0].width, 600);
        assert_eq!(covers[0].height, 900);
        server.join().unwrap();
    }

    #[test]
    fn remote_cover_download_validates_bytes_and_api_key_persists() {
        let dir = tempfile::tempdir().unwrap();
        assert!(steamgriddb_api_key(dir.path()).is_none() || std::env::var("STEAMGRIDDB_API_KEY").is_ok());
        set_steamgriddb_api_key(dir.path(), Some("  my-sgdb-key  ".into())).unwrap();
        assert_eq!(
            load(dir.path()).steamgriddb_api_key.as_deref(),
            Some("my-sgdb-key")
        );
        set_steamgriddb_api_key(dir.path(), None).unwrap();
        assert!(load(dir.path()).steamgriddb_api_key.is_none());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for (idx, stream) in listener.incoming().take(2).enumerate() {
                let mut stream = stream.unwrap();
                let mut req = Vec::new();
                let mut b = [0u8; 1];
                while !req.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut b).unwrap();
                    req.push(b[0]);
                }
                let body: Vec<u8> = if idx == 0 {
                    sample_png()
                } else {
                    b"not-an-image".to_vec()
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let client = Client::builder().build().unwrap();
        let saved = import_remote_cover_from(
            dir.path(),
            "steam:620",
            &client,
            &format!("http://{addr}/good.png"),
        )
        .unwrap();
        assert!(Path::new(&saved).is_file());
        assert!(
            import_remote_cover_from(
                dir.path(),
                "steam:620",
                &client,
                &format!("http://{addr}/bad.txt"),
            )
            .is_err()
        );
        assert_eq!(get(dir.path(), "steam:620").cover_path.as_deref(), Some(saved.as_str()));

        // Deleting the managed cover file on disk causes load() to prune it cleanly.
        fs::remove_file(&saved).unwrap();
        assert!(get(dir.path(), "steam:620").cover_path.is_none());
        server.join().unwrap();
    }
}
