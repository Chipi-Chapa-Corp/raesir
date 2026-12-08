pub mod comet;
pub mod tools;

use crate::{storage, util};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tools::{GOGDL, Gogdl, last_json_object};

const CLIENT_ID: &str = "46899977096215655";
pub const LOGIN_URL: &str = "https://auth.gog.com/auth?client_id=46899977096215655&redirect_uri=https%3A%2F%2Fembed.gog.com%2Fon_login_success%3Forigin%3Dclient&response_type=code&layout=galaxy";
pub const REDIRECT_PREFIX: &str = "https://embed.gog.com/on_login_success";
const DEFAULT_LANGUAGE: &str = "en-US";
const WORKERS: usize = 6;

pub fn store_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("gog_store")
}

pub fn auth_file(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("auth.json")
}

pub fn config_file(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("config.json")
}

pub fn library_file(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("library.json")
}

pub fn api_cache_file(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("api_cache.json")
}

pub fn installed_file(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("installed.json")
}

pub fn updates_file(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("updates.json")
}

pub fn gogdl_config_dir(data_dir: &Path) -> PathBuf {
    store_dir(data_dir).join("gogdl")
}

pub fn default_install_dir(data_dir: &Path) -> PathBuf {
    crate::platform::home()
        .map(|h| h.join("Games/GOG"))
        .unwrap_or_else(|| data_dir.join("gog_games"))
}

pub fn managed_install_supported() -> bool {
    GOGDL.supported()
}

pub fn managed_installed(data_dir: &Path) -> bool {
    GOGDL.managed_installed(data_dir)
}

pub fn find_gogdl(data_dir: &Path, custom: Option<&Path>) -> Option<PathBuf> {
    GOGDL.find(data_dir, custom)
}

pub fn install_gogdl(data_dir: &Path) -> Result<PathBuf, String> {
    GOGDL.ensure(data_dir, None)
}

pub fn uninstall_gogdl(data_dir: &Path) -> Result<(), String> {
    GOGDL.uninstall_managed(data_dir)?;
    let _ = tools::COMET.uninstall_managed(data_dir);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub user_id: String,
    pub username: String,
    #[serde(default)]
    pub avatar_url: String,
}

#[derive(Clone)]
pub struct Credentials {
    pub access_token: String,
    pub user_id: String,
    pub refresh_token: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GogLibraryEntry {
    pub app_name: String,
    pub title: String,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub store_url: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub developer: String,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub release_date: String,
    #[serde(default)]
    pub is_linux_native: bool,
    #[serde(default)]
    pub is_windows: bool,
    #[serde(default)]
    pub folder_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GogInstalled {
    pub app_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub install_path: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub installed_dlcs: Vec<String>,
    #[serde(default)]
    pub version_etag: String,
    #[serde(default)]
    pub build_id: String,
    #[serde(default)]
    pub pinned_version: bool,
    #[serde(default)]
    pub from_galaxy: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallInfo {
    pub platform: String,
    pub languages: Vec<String>,
    pub dlcs: Vec<DlcInfo>,
    pub build_id: String,
    pub version_name: String,
    pub folder_name: String,
    pub version_etag: String,
    pub download_size: u64,
    pub disk_size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DlcInfo {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GogGameInfoFile {
    pub game_id: String,
    pub client_id: Option<String>,
    pub name: String,
    pub build_id: Option<String>,
    pub executable: Option<String>,
    pub arguments: Vec<String>,
    pub working_dir: Option<String>,
}

fn read_json_value(path: &Path) -> Option<Value> {
    let bytes = util::read_limited(fs::File::open(path).ok()?, 16 * 1024 * 1024).ok()??;
    serde_json::from_slice(&bytes).ok()
}

pub fn is_logged_in(data_dir: &Path) -> bool {
    let has_tokens = read_json_value(&auth_file(data_dir))
        .is_some_and(|auth| auth.get(CLIENT_ID).is_some_and(Value::is_object));
    let flagged = read_json_value(&config_file(data_dir))
        .is_some_and(|c| c.get("isLoggedIn").and_then(Value::as_bool) == Some(true));
    has_tokens && flagged
}

pub fn account(data_dir: &Path) -> Option<Account> {
    let config = read_json_value(&config_file(data_dir))?;
    let user = config.get("userData")?;
    let user_id = id_text(user.get("galaxyUserId"))?;
    let username = user
        .get("username")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let avatar_url = user
        .get("avatarUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Some(Account {
        user_id,
        username,
        avatar_url,
    })
}

fn stored_refresh_token(data_dir: &Path) -> Option<String> {
    let auth = read_json_value(&auth_file(data_dir))?;
    auth.get(CLIENT_ID)?
        .get("refresh_token")?
        .as_str()
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

pub fn extract_code(input: &str) -> Option<String> {
    let text = input.trim().trim_matches('"');
    if text.is_empty() {
        return None;
    }
    if text.starts_with("http") {
        let query = text.split_once('?')?.1;
        let query = query.split('#').next().unwrap_or(query);
        return query
            .split('&')
            .find_map(|kv| kv.strip_prefix("code="))
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
    }
    (!text.contains(char::is_whitespace)).then(|| text.to_owned())
}

pub fn parse_credentials(stdout: &str) -> Result<Credentials, String> {
    let doc = last_json_object(stdout).ok_or_else(|| "You are not signed in to GOG".to_owned())?;
    if doc.get("error").and_then(Value::as_bool) == Some(true) {
        return Err("GOG did not accept that authorization code".into());
    }
    let access_token = id_text(doc.get("access_token"))
        .ok_or_else(|| "You are not signed in to GOG".to_owned())?;
    let user_id =
        id_text(doc.get("user_id")).ok_or_else(|| "You are not signed in to GOG".to_owned())?;
    let refresh_token = id_text(doc.get("refresh_token")).unwrap_or_default();
    Ok(Credentials {
        access_token,
        user_id,
        refresh_token,
    })
}

pub fn credentials(data_dir: &Path, gogdl: &Gogdl) -> Result<Credentials, String> {
    credentials_within(data_dir, gogdl, Duration::from_secs(30))
}

pub fn credentials_within(
    data_dir: &Path,
    gogdl: &Gogdl,
    timeout: Duration,
) -> Result<Credentials, String> {
    let out = gogdl.run_within(&["auth"], timeout)?;
    let mut creds = parse_credentials(&out.stdout).map_err(|err| {
        let refused = last_json_object(&out.stdout)
            .is_some_and(|d| d.get("error").and_then(Value::as_bool) == Some(true));
        if refused && is_logged_in(data_dir) {
            "Your GOG sign-in expired. Sign in again.".to_owned()
        } else {
            err
        }
    })?;
    if creds.refresh_token.is_empty() {
        creds.refresh_token = stored_refresh_token(data_dir).unwrap_or_default();
    }
    Ok(creds)
}

pub fn galaxy_login(
    data_dir: &Path,
    custom_gogdl: Option<&Path>,
) -> Result<Option<comet::GalaxyLogin>, String> {
    if !is_logged_in(data_dir) {
        return Ok(None);
    }
    let gogdl = Gogdl::locate(data_dir, custom_gogdl)?;
    let creds = credentials_within(data_dir, &gogdl, Duration::from_secs(20))?;
    let username = account(data_dir)
        .map(|a| a.username)
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| creds.user_id.clone());
    Ok(Some(comet::GalaxyLogin {
        access_token: creds.access_token,
        refresh_token: creds.refresh_token,
        user_id: creds.user_id,
        username,
    }))
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    crate::http::build(
        reqwest::blocking::Client::builder(),
        Duration::from_secs(30),
    )
}

fn api_get_json(client: &reqwest::blocking::Client, url: &str, token: &str) -> Result<Value, String> {
    let resp = client
        .get(url)
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .map_err(|e| format!("GOG request failed: {e}"))?;
    let status = resp.status().as_u16();
    if status == 401 {
        return Err("Your GOG sign-in expired. Sign in again.".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("GOG API returned HTTP {status}"));
    }
    let bytes = util::read_limited(resp, 32 * 1024 * 1024)
        .map_err(|e| e.to_string())?
        .ok_or("GOG API response too large")?;
    serde_json::from_slice(&bytes).map_err(|e| format!("Invalid GOG JSON: {e}"))
}

pub fn login_with_code(
    data_dir: &Path,
    custom_gogdl: Option<&Path>,
    input: &str,
) -> Result<Account, String> {
    let code = extract_code(input)
        .ok_or_else(|| "Paste the GOG authorization code or redirect URL.".to_owned())?;
    let gogdl = Gogdl::locate_or_install(data_dir, custom_gogdl)?;
    let out = gogdl.run(&["auth", "--code", &code])?;
    if !out.success && last_json_object(&out.stdout).is_none() {
        let why = out.error_summary();
        return Err(if why.is_empty() {
            "Failed to sign in with gogdl".into()
        } else {
            format!("Failed to sign in with gogdl: {why}")
        });
    }
    let creds = parse_credentials(&out.stdout)?;
    let client = http_client()?;
    let url = format!("https://users.gog.com/users/{}", creds.user_id);
    let doc = api_get_json(&client, &url, &creds.access_token)?;
    let account = account_from_user(&creds.user_id, &doc);
    save_account(data_dir, &account)?;
    Ok(account)
}

fn account_from_user(user_id: &str, doc: &Value) -> Account {
    let username = doc
        .get("username")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let avatar_url = doc
        .get("avatar")
        .and_then(|a| {
            ["medium_2x", "medium"]
                .iter()
                .find_map(|k| a.get(*k).and_then(Value::as_str))
        })
        .unwrap_or_default()
        .to_owned();
    Account {
        user_id: user_id.to_owned(),
        username,
        avatar_url,
    }
}

pub fn save_account(data_dir: &Path, account: &Account) -> Result<(), String> {
    storage::write_json(
        &config_file(data_dir),
        &json!({
            "isLoggedIn": true,
            "userData": {
                "username": account.username,
                "galaxyUserId": account.user_id,
                "avatarUrl": account.avatar_url,
            }
        }),
    )
}

pub fn logout(data_dir: &Path) -> Result<(), String> {
    let _ = fs::remove_file(auth_file(data_dir));
    let _ = fs::remove_file(config_file(data_dir));
    let _ = fs::remove_file(api_cache_file(data_dir));
    let _ = fs::remove_file(updates_file(data_dir));
    let installed_ids: std::collections::HashSet<String> = load_installed(data_dir)
        .into_iter()
        .map(|i| i.app_name)
        .collect();
    let kept: Vec<GogLibraryEntry> = load_library(data_dir)
        .into_iter()
        .filter(|g| installed_ids.contains(&g.app_name))
        .collect();
    if kept.is_empty() {
        let _ = fs::remove_file(library_file(data_dir));
    } else {
        storage::write_json(&library_file(data_dir), &kept)?;
    }
    Ok(())
}

pub fn id_text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn localized(v: Option<&Value>) -> Option<String> {
    let text = match v? {
        Value::String(s) => s.as_str(),
        Value::Object(map) => map
            .get("*")
            .and_then(Value::as_str)
            .or_else(|| map.values().find_map(Value::as_str))?,
        _ => return None,
    };
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn https_url(url: &str) -> String {
    match url.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_owned(),
    }
}

fn image_url(image: Option<&Value>, ext: &str) -> Option<String> {
    let format = image?.get("url_format")?.as_str()?;
    let url = format.replace("{formatter}", "").replace("{ext}", ext);
    Some(https_url(&url))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Release {
    external_id: String,
    certificate: String,
}

fn releases_url(user_id: &str, page_token: Option<&str>) -> String {
    let base = format!("https://galaxy-library.gog.com/users/{user_id}/releases");
    match page_token {
        Some(token) => format!("{base}?page_token={}", crate::catalog::encode(token)),
        None => base,
    }
}

fn parse_release_page(doc: &Value) -> (Vec<Release>, Option<String>) {
    let releases = doc
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|i| i.get("platform_id").and_then(Value::as_str) == Some("gog"))
                .filter_map(|i| {
                    Some(Release {
                        external_id: id_text(i.get("external_id"))?,
                        certificate: i
                            .get("certificate")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let next = doc
        .get("next_page_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    (releases, next)
}

pub fn entry_from_gamesdb(external_id: &str, doc: &Value, folder_name: &str) -> Option<GogLibraryEntry> {
    if !matches!(doc.get("type").and_then(Value::as_str), Some("game" | "mod")) {
        return None;
    }
    let game = doc.get("game")?;
    if game.get("visible_in_library").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let title = localized(doc.get("title")).or_else(|| localized(game.get("title")))?;
    let background = image_url(game.get("background"), "webp");
    let cover = image_url(game.get("vertical_cover"), "jpg")
        .or_else(|| image_url(game.get("logo"), "jpg"))
        .or_else(|| background.clone());
    let icon = image_url(game.get("square_icon"), "jpg").or_else(|| image_url(game.get("icon"), "jpg"));
    let developers: Vec<String> = game
        .get("developers")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|d| localized(d.get("name"))).collect())
        .unwrap_or_default();
    let genres: Vec<String> = game
        .get("genres")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|g| localized(g.get("name"))).collect())
        .unwrap_or_default();
    let has_os = |slug: &str| {
        doc.get("supported_operating_systems")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter()
                    .any(|o| o.get("slug").and_then(Value::as_str) == Some(slug))
            })
    };
    let slug = game
        .get("slug")
        .or_else(|| doc.get("slug"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    Some(GogLibraryEntry {
        app_name: external_id.to_owned(),
        title,
        cover,
        background,
        icon,
        store_url: slug.map(|s| format!("https://www.gog.com/game/{s}")),
        description: localized(doc.get("summary")).unwrap_or_default(),
        developer: developers.join(", "),
        genres,
        release_date: game
            .get("first_release_date")
            .or_else(|| doc.get("first_release_date"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        is_linux_native: has_os("linux"),
        is_windows: has_os("windows") || !has_os("linux"),
        folder_name: folder_name.to_owned(),
    })
}

pub fn entry_from_product(external_id: &str, doc: &Value, folder_name: &str) -> Option<GogLibraryEntry> {
    if doc
        .get("game_type")
        .and_then(Value::as_str)
        .is_some_and(|t| t != "game")
    {
        return None;
    }
    let title = localized(doc.get("title"))?;
    let images = doc.get("images");
    let img = |k: &str| {
        images
            .and_then(|i| i.get(k))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(https_url)
    };
    let cover = img("logo2x").or_else(|| img("logo"));
    let compat = |os: &str| {
        doc.pointer(&format!("/content_system_compatibility/{os}"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let slug = doc
        .get("slug")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    Some(GogLibraryEntry {
        app_name: external_id.to_owned(),
        title,
        cover,
        background: img("background"),
        icon: img("icon"),
        store_url: slug.map(|s| format!("https://www.gog.com/game/{s}")),
        description: localized(doc.pointer("/description/lead")).unwrap_or_default(),
        developer: String::new(),
        genres: Vec::new(),
        release_date: String::new(),
        is_linux_native: compat("linux"),
        is_windows: compat("windows") || !compat("linux"),
        folder_name: folder_name.to_owned(),
    })
}

pub fn load_library(data_dir: &Path) -> Vec<GogLibraryEntry> {
    read_json_value(&library_file(data_dir))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

pub fn refresh_library(data_dir: &Path, custom_gogdl: Option<&Path>) -> Result<usize, String> {
    if crate::http::network_disabled() || !is_logged_in(data_dir) {
        return Ok(load_library(data_dir).len());
    }
    let gogdl = Gogdl::locate(data_dir, custom_gogdl)?;
    let creds = credentials(data_dir, &gogdl)?;
    let client = http_client()?;

    let mut releases = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..500 {
        let doc = api_get_json(&client, &releases_url(&creds.user_id, token.as_deref()), &creds.access_token)?;
        let (page, next) = parse_release_page(&doc);
        for rel in page {
            if !releases.iter().any(|r: &Release| r.external_id == rel.external_id) {
                releases.push(rel);
            }
        }
        match next {
            Some(n) if token.as_deref() != Some(n.as_str()) => token = Some(n),
            _ => break,
        }
    }

    let saved = load_library(data_dir);
    let folders: HashMap<String, String> = saved
        .iter()
        .filter(|g| !g.folder_name.is_empty())
        .map(|g| (g.app_name.clone(), g.folder_name.clone()))
        .collect();
    let mut api_cache: serde_json::Map<String, Value> = read_json_value(&api_cache_file(data_dir))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    let next_idx = AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<Option<(Option<GogLibraryEntry>, Option<(String, Value)>)>>> =
        std::sync::Mutex::new((0..releases.len()).map(|_| None).collect());

    std::thread::scope(|scope| {
        for _ in 0..WORKERS.clamp(1, releases.len().max(1)) {
            scope.spawn(|| loop {
                let i = next_idx.fetch_add(1, Ordering::SeqCst);
                let Some(rel) = releases.get(i) else { break };
                let folder = folders.get(&rel.external_id).map_or("", String::as_str);
                let cache_key = format!("gog_{}", rel.external_id);
                let cached = api_cache.get(&cache_key);
                let loaded = fetch_release_metadata(&client, &creds, rel, cached, folder, &saved);
                results.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(loaded);
            });
        }
    });

    let mut entries = Vec::new();
    for item in results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .flatten()
    {
        if let Some((k, v)) = item.1 {
            api_cache.insert(k, v);
        }
        if let Some(entry) = item.0 {
            entries.push(entry);
        }
    }
    let _ = storage::write_json(&api_cache_file(data_dir), &Value::Object(api_cache));
    let count = entries.len();
    storage::write_json(&library_file(data_dir), &entries)?;
    Ok(count)
}

fn fetch_release_metadata(
    client: &reqwest::blocking::Client,
    creds: &Credentials,
    rel: &Release,
    cached: Option<&Value>,
    folder_name: &str,
    saved: &[GogLibraryEntry],
) -> (Option<GogLibraryEntry>, Option<(String, Value)>) {
    let id = &rel.external_id;
    let url = format!("https://gamesdb.gog.com/platforms/gog/external_releases/{id}");
    let cached_etag = cached
        .and_then(|c| c.get("etag"))
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty());
    let cached_data = cached.and_then(|c| c.get("data"));
    let mut req = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", creds.access_token))
        .header("X-GOG-Library-Cert", &rel.certificate);
    if let (Some(etag), Some(_)) = (cached_etag, cached_data) {
        req = req.header("If-None-Match", etag);
    }
    if let Ok(resp) = req.send() {
        let status = resp.status().as_u16();
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if (200..300).contains(&status)
            && let Ok(Some(bytes)) = util::read_limited(resp, 8 * 1024 * 1024)
            && let Ok(doc) = serde_json::from_slice::<Value>(&bytes)
        {
            let entry = entry_from_gamesdb(id, &doc, folder_name);
            return (
                entry,
                Some((format!("gog_{id}"), json!({"etag": etag, "data": doc}))),
            );
        }
        if status == 304
            && let Some(data) = cached_data
        {
            return (entry_from_gamesdb(id, data, folder_name), None);
        }
        if matches!(status, 404 | 410) {
            let fallback_url = format!("https://api.gog.com/products/{id}?expand=description");
            if let Ok(doc) = api_get_json(client, &fallback_url, &creds.access_token) {
                return (entry_from_product(id, &doc, folder_name), None);
            }
            return (None, None);
        }
    }
    if let Some(data) = cached_data {
        return (entry_from_gamesdb(id, data, folder_name), None);
    }
    (
        saved.iter().find(|g| g.app_name == *id).cloned(),
        None,
    )
}

pub fn load_installed(data_dir: &Path) -> Vec<GogInstalled> {
    read_json_value(&installed_file(data_dir))
        .and_then(|v| v.get("installed").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

pub fn get_installed(data_dir: &Path, app_name: &str) -> Option<GogInstalled> {
    load_installed(data_dir)
        .into_iter()
        .find(|i| i.app_name == app_name)
}

pub fn upsert_installed(data_dir: &Path, entry: GogInstalled) -> Result<(), String> {
    let mut list = load_installed(data_dir);
    if let Some(existing) = list.iter_mut().find(|i| i.app_name == entry.app_name) {
        *existing = entry;
    } else {
        list.push(entry);
    }
    storage::write_json(&installed_file(data_dir), &json!({ "installed": list }))
}

pub fn remove_installed(data_dir: &Path, app_name: &str) -> Result<(), String> {
    let mut list = load_installed(data_dir);
    list.retain(|i| i.app_name != app_name);
    storage::write_json(&installed_file(data_dir), &json!({ "installed": list }))
}

pub fn parse_install_info(platform: &str, doc: &Value) -> InstallInfo {
    let bytes_of = |v: Option<&Value>| {
        v.and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.) as u64)))
            .unwrap_or(0)
    };
    let (download_size, disk_size) = if platform == "linux" {
        (bytes_of(doc.get("download_size")), bytes_of(doc.get("disk_size")))
    } else {
        let shared = doc.pointer("/size/*");
        let en = doc.pointer("/size/en-US");
        (
            bytes_of(shared.and_then(|s| s.get("download_size")))
                + bytes_of(en.and_then(|s| s.get("download_size"))),
            bytes_of(shared.and_then(|s| s.get("disk_size")))
                + bytes_of(en.and_then(|s| s.get("disk_size"))),
        )
    };
    let languages = doc
        .get("languages")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let dlcs = doc
        .get("dlcs")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|d| {
                    Some(DlcInfo {
                        id: id_text(d.get("id"))?,
                        title: id_text(d.get("title")).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    InstallInfo {
        platform: platform.to_owned(),
        languages,
        dlcs,
        build_id: id_text(doc.get("buildId")).unwrap_or_default(),
        version_name: id_text(doc.get("versionName")).unwrap_or_default(),
        folder_name: id_text(doc.get("folder_name")).unwrap_or_default(),
        version_etag: id_text(doc.get("versionEtag")).unwrap_or_default(),
        download_size,
        disk_size,
    }
}

pub fn fetch_install_info(gogdl: &Gogdl, app_name: &str, platform: &str) -> Result<InstallInfo, String> {
    let out = gogdl.run(&["info", app_name, "--os", platform])?;
    if out.stderr.contains("Game doesn't support content system api") {
        return Err(format!("This game cannot be installed for {platform}"));
    }
    let doc = last_json_object(&out.stdout).filter(|_| out.success).ok_or_else(|| {
        let why = out.error_summary();
        if why.is_empty() {
            "gogdl could not read the install information".to_owned()
        } else {
            format!("gogdl could not read the install information: {why}")
        }
    })?;
    Ok(parse_install_info(platform, &doc))
}

pub fn download_args(
    verb: &str,
    app_name: &str,
    platform: &str,
    path: &Path,
    support: &Path,
    language: &str,
    dlcs: &[String],
) -> Vec<String> {
    let mut args = vec![
        verb.to_owned(),
        app_name.to_owned(),
        "--platform".into(),
        platform.to_owned(),
        "--path".into(),
        path.to_string_lossy().into_owned(),
        "--support".into(),
        support.to_string_lossy().into_owned(),
        "--lang".into(),
        if language.is_empty() {
            DEFAULT_LANGUAGE.to_owned()
        } else {
            language.to_owned()
        },
    ];
    if dlcs.is_empty() {
        args.push("--skip-dlcs".into());
    } else {
        args.push("--with-dlcs".into());
        args.push("--dlcs".into());
        args.push(dlcs.join(","));
    }
    args
}

pub fn parse_game_info_file(path: &Path) -> Option<GogGameInfoFile> {
    let doc = read_json_value(path)?;
    let game_id = id_text(doc.get("gameId")).or_else(|| id_text(doc.get("rootGameId")))?;
    let client_id = id_text(doc.get("clientId"));
    let name = doc
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let build_id = id_text(doc.get("buildId"));
    let tasks = doc.get("playTasks").and_then(Value::as_array);
    let task = tasks.and_then(|list| {
        list.iter()
            .find(|t| {
                t.get("isPrimary").and_then(Value::as_bool) == Some(true)
                    && t.get("type").and_then(Value::as_str) == Some("FileTask")
            })
            .or_else(|| {
                list.iter()
                    .find(|t| t.get("type").and_then(Value::as_str) == Some("FileTask"))
            })
    });
    let executable = task
        .and_then(|t| t.get("path").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let working_dir = task
        .and_then(|t| t.get("workingDir").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let arguments = task
        .and_then(|t| t.get("arguments").and_then(Value::as_str))
        .and_then(shlex::split)
        .unwrap_or_default();
    Some(GogGameInfoFile {
        game_id,
        client_id,
        name,
        build_id,
        executable,
        arguments,
        working_dir,
    })
}

pub fn read_game_info(install_path: &Path, app_name: &str) -> Option<GogGameInfoFile> {
    let direct = install_path.join(format!("goggame-{app_name}.info"));
    if direct.is_file() {
        return parse_game_info_file(&direct);
    }
    let nested = install_path.join("game").join(format!("goggame-{app_name}.info"));
    if nested.is_file() {
        return parse_game_info_file(&nested);
    }
    fs::read_dir(install_path)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("goggame-") && n.ends_with(".info"))
        })
        .and_then(|p| parse_game_info_file(&p))
}

pub fn client_id_for_game(data_dir: &Path, app_name: &str, install_path: Option<&Path>) -> Option<String> {
    if let Some(dir) = install_path
        && let Some(info) = read_game_info(dir, app_name)
        && let Some(id) = info.client_id
    {
        return Some(id);
    }
    let manifest = tools::manifest_file(&gogdl_config_dir(data_dir), app_name);
    if let Some(doc) = read_json_value(&manifest)
        && let Some(id) = id_text(doc.get("clientId"))
    {
        return Some(id);
    }
    None
}

pub fn safe_to_remove(folder: &Path, home: Option<&Path>) -> bool {
    if !folder.is_absolute() {
        return false;
    }
    if folder
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    if home.is_some_and(|h| folder == h) {
        return false;
    }
    let depth = folder
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    depth >= 2
}

pub fn uninstall_game(data_dir: &Path, app_name: &str) -> Result<Option<String>, String> {
    if let Some(entry) = get_installed(data_dir, app_name) {
        if entry.from_galaxy {
            forget_game(data_dir, app_name)?;
            return Ok(Some(
                "Removed from Raesir; files managed by GOG Galaxy were kept.".into(),
            ));
        }
        let folder = Path::new(&entry.install_path);
        let home = crate::platform::home();
        if entry.install_path.is_empty() || !safe_to_remove(folder, home.as_deref()) {
            return Err(format!("Refusing to delete unsafe path {}", entry.install_path));
        }
        if folder.exists() {
            fs::remove_dir_all(folder)
                .map_err(|e| format!("Could not delete {}: {e}", entry.install_path))?;
        }
    }
    forget_game(data_dir, app_name)?;
    Ok(None)
}

pub fn forget_game(data_dir: &Path, app_name: &str) -> Result<(), String> {
    let cfg = gogdl_config_dir(data_dir);
    let _ = fs::remove_file(tools::manifest_file(&cfg, app_name));
    let _ = fs::remove_dir_all(tools::support_dir(&cfg, app_name));
    remove_installed(data_dir, app_name)?;
    forget_update(data_dir, app_name);
    Ok(())
}

pub fn manifest_urls(builds: &Value) -> Vec<String> {
    let items = builds
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some(build) = items
        .iter()
        .find(|b| b.get("branch").is_none_or(Value::is_null))
        .or_else(|| items.first())
    else {
        return Vec::new();
    };
    let urls: Vec<String> = build
        .get("urls")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|u| u.get("url").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if urls.is_empty() {
        build
            .get("link")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .into_iter()
            .collect()
    } else {
        urls
    }
}

pub fn newer_manifest(status: u16, etag: Option<&str>, stored: &str) -> bool {
    status == 200 && etag.is_some_and(|e| !e.is_empty() && e != stored)
}

pub fn linux_installer_version(product: &Value) -> Option<String> {
    let installers = product.pointer("/downloads/installers")?.as_array()?;
    let installer = installers
        .iter()
        .find(|i| i.get("os").and_then(Value::as_str) == Some("linux"))?;
    installer
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

pub fn check_updates(data_dir: &Path, custom_gogdl: Option<&Path>) -> Result<Vec<String>, String> {
    if crate::http::network_disabled() || !is_logged_in(data_dir) {
        return Ok(Vec::new());
    }
    let gogdl = Gogdl::locate(data_dir, custom_gogdl)?;
    let creds = credentials(data_dir, &gogdl)?;
    let client = http_client()?;
    let games: Vec<GogInstalled> = load_installed(data_dir)
        .into_iter()
        .filter(|g| !g.pinned_version && !g.from_galaxy)
        .collect();
    let mut updates = Vec::new();
    for game in &games {
        if check_one_update(&client, &creds.access_token, game).unwrap_or(false) {
            updates.push(game.app_name.clone());
        }
    }
    let _ = storage::write_json(&updates_file(data_dir), &json!({ "updates": updates }));
    Ok(updates)
}

fn check_one_update(
    client: &reqwest::blocking::Client,
    token: &str,
    game: &GogInstalled,
) -> Result<bool, String> {
    if game.platform == "linux" {
        let url = format!("https://api.gog.com/products/{}?expand=downloads", game.app_name);
        let product = api_get_json(client, &url, token)?;
        return Ok(linux_installer_version(&product)
            .is_some_and(|v| !v.is_empty() && v != game.version));
    }
    if game.version_etag.is_empty() {
        return Ok(false);
    }
    let builds_url = format!(
        "https://content-system.gog.com/products/{}/os/{}/builds?generation=2&_version=2",
        game.app_name,
        if game.platform.is_empty() {
            "windows"
        } else {
            &game.platform
        }
    );
    let builds = api_get_json(client, &builds_url, token)?;
    for url in manifest_urls(&builds) {
        if let Ok(resp) = client
            .get(&url)
            .header("Authorization", format!("Bearer {token}"))
            .header("If-None-Match", &game.version_etag)
            .send()
        {
            let status = resp.status().as_u16();
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            if status == 304 || status == 200 {
                return Ok(newer_manifest(status, etag.as_deref(), &game.version_etag));
            }
        }
    }
    Ok(false)
}

pub fn cached_updates(data_dir: &Path) -> Vec<String> {
    read_json_value(&updates_file(data_dir))
        .and_then(|v| v.get("updates").and_then(Value::as_array).cloned())
        .map(|list| {
            list.into_iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub fn forget_update(data_dir: &Path, app_name: &str) {
    let mut updates = cached_updates(data_dir);
    let before = updates.len();
    updates.retain(|id| id != app_name);
    if updates.len() != before {
        let _ = storage::write_json(&updates_file(data_dir), &json!({ "updates": updates }));
    }
}

pub fn resolve_launch_executable(install_path: &Path, app_name: &str) -> Option<(PathBuf, Vec<String>, Option<PathBuf>)> {
    if let Some(info) = read_game_info(install_path, app_name)
        && let Some(rel) = info.executable
    {
        let normalized = rel.replace('\\', "/");
        for base in [install_path.to_path_buf(), install_path.join("game")] {
            let candidate = base.join(&normalized);
            if candidate.is_file() {
                let cwd = info
                    .working_dir
                    .as_deref()
                    .map(|d| base.join(d.replace('\\', "/")))
                    .filter(|p| p.is_dir())
                    .or_else(|| candidate.parent().map(Path::to_path_buf));
                return Some((candidate, info.arguments, cwd));
            }
        }
    }
    let start_sh = install_path.join("start.sh");
    if start_sh.is_file() {
        return Some((start_sh, Vec::new(), Some(install_path.to_path_buf())));
    }
    None
}

pub fn is_windows_build(install_path: &Path, app_name: &str, installed_platform: Option<&str>) -> bool {
    if let Some(platform) = installed_platform {
        return platform.eq_ignore_ascii_case("windows");
    }
    if install_path.join("start.sh").is_file() {
        return false;
    }
    resolve_launch_executable(install_path, app_name).is_some_and(|(exe, _, _)| {
        exe.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    })
}

pub fn prepare_install_env(data_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "GOGDL_CONFIG_PATH".into(),
        gogdl_config_dir(data_dir).to_string_lossy().into_owned(),
    );
    env
}

pub fn parse_gogdl_progress(text: &str) -> Option<(u8, Option<u64>)> {
    let mut percent = None;
    let mut downloaded = None;
    for line in text.lines() {
        if let Some(rest) = line.split("= Progress:").nth(1)
            && let Some(token) = rest.split_whitespace().next()
            && let Ok(val) = token.trim_end_matches('%').parse::<f64>()
            && val.is_finite()
        {
            percent = Some(val.clamp(0., 100.).round() as u8);
        }
        if let Some(rest) = line.split("= Downloaded:").nth(1) {
            let mut parts = rest.split_whitespace();
            if let (Some(num), Some(unit)) = (parts.next(), parts.next())
                && let Ok(val) = num.parse::<f64>()
                && val.is_finite()
            {
                let mult = match unit.trim_end_matches(',') {
                    "GiB" => 1024. * 1024. * 1024.,
                    "MiB" => 1024. * 1024.,
                    "KiB" => 1024.,
                    "GB" => 1_000_000_000.,
                    "MB" => 1_000_000.,
                    "KB" => 1_000.,
                    _ => 1.,
                };
                downloaded = Some((val * mult).max(0.) as u64);
            }
        }
    }
    percent.map(|p| (p, downloaded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_auth_codes_from_bare_code_and_redirect_urls() {
        let code = "AbC123-xyz_Code0123";
        assert_eq!(extract_code(code).as_deref(), Some(code));
        assert_eq!(extract_code(&format!(" \"{code}\" \n")).as_deref(), Some(code));
        assert_eq!(
            extract_code(&format!("{REDIRECT_PREFIX}?origin=client&code={code}&x=1#top")).as_deref(),
            Some(code)
        );
        assert_eq!(extract_code(REDIRECT_PREFIX), None);
        assert_eq!(extract_code("two words"), None);
        assert_eq!(extract_code(""), None);
    }

    #[test]
    fn parses_credentials_and_handles_errors() {
        let creds = parse_credentials(
            r#"noise
{"access_token":"tok","user_id":4242,"refresh_token":"ref"}"#,
        )
        .unwrap();
        assert_eq!(creds.access_token, "tok");
        assert_eq!(creds.user_id, "4242");
        assert_eq!(creds.refresh_token, "ref");
        assert!(parse_credentials(r#"{"error":true}"#).is_err());
        assert!(parse_credentials("null").is_err());
    }

    #[test]
    fn parses_gamesdb_and_product_metadata() {
        let release = json!({
            "type": "game",
            "title": {"*": "  The Witcher: Enhanced Edition  "},
            "summary": {"*": "Monster hunting."},
            "supported_operating_systems": [{"slug": "windows"}, {"slug": "linux"}],
            "game": {
                "slug": "the_witcher",
                "visible_in_library": true,
                "genres": [{"name": {"*": "RPG"}}],
                "developers": [{"name": "CD PROJEKT RED"}],
                "first_release_date": "2007-10-26T00:00:00+0000",
                "vertical_cover": {"url_format": "https://images.gog.com/cov{formatter}.{ext}"},
                "background": {"url_format": "https://images.gog.com/bg{formatter}.{ext}"}
            }
        });
        let entry = entry_from_gamesdb("1207658924", &release, "The Witcher").unwrap();
        assert_eq!(entry.title, "The Witcher: Enhanced Edition");
        assert_eq!(entry.cover.as_deref(), Some("https://images.gog.com/cov.jpg"));
        assert_eq!(entry.store_url.as_deref(), Some("https://www.gog.com/game/the_witcher"));
        assert!(entry.is_linux_native);
        assert_eq!(entry.developer, "CD PROJEKT RED");

        let mut dlc = release.clone();
        dlc["type"] = json!("dlc");
        assert!(entry_from_gamesdb("1", &dlc, "").is_none());

        let product = json!({
            "title": "Fallback Game",
            "slug": "fallback_game",
            "game_type": "game",
            "images": {"logo2x": "//images.gog.com/logo.png"},
            "content_system_compatibility": {"windows": true, "linux": false}
        });
        let fb = entry_from_product("99", &product, "").unwrap();
        assert_eq!(fb.title, "Fallback Game");
        assert_eq!(fb.cover.as_deref(), Some("https://images.gog.com/logo.png"));
        assert!(!fb.is_linux_native);
    }

    #[test]
    fn parses_goggame_info_and_install_info_and_progress() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("MyGame");
        fs::create_dir_all(game.join("bin")).unwrap();
        fs::write(game.join("bin/game.exe"), b"MZ").unwrap();
        fs::write(
            game.join("goggame-1234.info"),
            r#"{"gameId":"1234","clientId":"9999","name":"My Game","buildId":"55","playTasks":[{"isPrimary":true,"type":"FileTask","path":"bin\\game.exe","workingDir":"bin","arguments":"--windowed"}]}"#,
        )
        .unwrap();
        let (exe, args, cwd) = resolve_launch_executable(&game, "1234").unwrap();
        assert_eq!(exe, game.join("bin/game.exe"));
        assert_eq!(args, ["--windowed"]);
        assert_eq!(cwd, Some(game.join("bin")));
        assert_eq!(client_id_for_game(dir.path(), "1234", Some(&game)).as_deref(), Some("9999"));
        assert!(is_windows_build(&game, "1234", None));

        let info = parse_install_info(
            "windows",
            &json!({
                "size": {"*": {"download_size": 1000, "disk_size": 2000}, "en-US": {"download_size": 100, "disk_size": 200}},
                "buildId": "900",
                "versionName": "1.5",
                "folder_name": "My Game",
                "versionEtag": "\"etag1\"",
                "languages": ["en-US"],
                "dlcs": [{"id": "77", "title": "DLC"}]
            }),
        );
        assert_eq!(info.download_size, 1100);
        assert_eq!(info.disk_size, 2200);
        assert_eq!(info.build_id, "900");
        assert_eq!(info.dlcs.len(), 1);

        let log = "[PROGRESS] INFO: = Progress: 42.50 4250/10000, Running for: 00:00:05\n[PROGRESS] INFO: = Downloaded: 10.00 MiB, Written: 12.00 MiB\n";
        assert_eq!(parse_gogdl_progress(log), Some((43, Some(10 * 1024 * 1024))));
    }

    #[test]
    fn updates_and_safe_uninstall_rules() {
        let builds = json!({"items": [
            {"branch": "beta", "urls": [{"url": "https://cdn/beta"}]},
            {"branch": null, "urls": [{"url": "https://cdn/public"}]}
        ]});
        assert_eq!(manifest_urls(&builds), ["https://cdn/public"]);
        assert!(newer_manifest(200, Some("\"b\""), "\"a\""));
        assert!(!newer_manifest(304, None, "\"a\""));
        assert!(!newer_manifest(200, Some("\"a\""), "\"a\""));

        let linux = json!({"downloads":{"installers":[{"os":"linux","version":"2.0"}]}});
        assert_eq!(linux_installer_version(&linux).as_deref(), Some("2.0"));

        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let game_dir = dir.path().join("Games/GameOne");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("a.bin"), b"data").unwrap();
        upsert_installed(
            &data,
            GogInstalled {
                app_name: "42".into(),
                platform: "windows".into(),
                install_path: game_dir.to_string_lossy().into_owned(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(uninstall_game(&data, "42").unwrap(), None);
        assert!(!game_dir.exists());
        assert!(get_installed(&data, "42").is_none());

        assert!(!safe_to_remove(Path::new("/"), None));
        assert!(!safe_to_remove(Path::new("/tmp"), None));
        assert!(!safe_to_remove(Path::new("relative/dir"), None));
        assert!(!safe_to_remove(Path::new("/home/user"), Some(Path::new("/home/user"))));
    }
}
