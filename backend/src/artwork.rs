use crate::{catalog, model::*};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    hash::{Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};

mod portraits;
pub use portraits::{cache_tag, fallback_applies};

#[derive(Clone, Serialize, Deserialize)]
pub struct Artwork {
    pub path: String,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeroAssets {
    pub hero: Option<String>,
    pub logo: Option<String>,
}

fn stem(game: &LibraryGame) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    game.key.hash(&mut hash);
    game.cover.hash(&mut hash);
    game.metadata_steam_appid.hash(&mut hash);
    game.metadata_launchbox_url.hash(&mut hash);
    if game.store == "steam" {
        "portrait-before-header-v3".hash(&mut hash);
    }
    if game.store == "xbox" {
        "portrait-v2".hash(&mut hash);
    }
    if matches!(game.store.as_str(), "epic" | "epic_v2") {
        "epic-portrait-v1".hash(&mut hash);
    }
    if game.store == "ubisoft" {
        "localized-portrait-v1".hash(&mut hash);
    }
    if game.store == "ea" {
        "ea-portrait-v1".hash(&mut hash);
    }
    if matches!(game.store.as_str(), "emulated" | "sideload") {
        game.title.hash(&mut hash);
        "custom-launchbox-v1".hash(&mut hash);
    }
    format!("{:016x}", hash.finish())
}
pub fn cached(game: &LibraryGame, root: &Path) -> Option<Artwork> {
    let stem = stem(game);
    let path = root.join(format!("{stem}.img"));
    if !path.is_file() {
        return None;
    }
    let title = fs::read(root.join(format!("{stem}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("title").and_then(|v| v.as_str()).map(str::to_owned));
    Some(Artwork {
        path: path.to_string_lossy().into(),
        title,
    })
}
pub fn fetch(game: &LibraryGame, root: &Path) -> Result<Artwork, String> {
    fetch_cancelable(game, root, &AtomicBool::new(false))
}

pub fn fetch_cancelable(
    game: &LibraryGame,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Artwork, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    if fallback_applies(game)
        && let Some(art) = portraits::fetch(game, root, cancel)
    {
        return Ok(art);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    if let Some(path) = game.cover.as_ref().filter(|p| Path::new(p).is_file()) {
        return Ok(Artwork {
            path: path.clone(),
            title: None,
        });
    }
    if let Some(value) = cached(game, root) {
        return Ok(value);
    }
    if crate::http::network_disabled() {
        return Err("Artwork networking disabled for diagnostics".into());
    }
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let key = stem(game);
    let missing = root.join(format!("{key}.lookup-v3.missing"));
    if fs::metadata(&missing)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|d| d < Duration::from_secs(86400))
    {
        return Err("Artwork is not available yet".into());
    }
    // Artwork fails fast; details helpers called below inherit this timeout.
    static HTTP: crate::http::Shared = std::sync::LazyLock::new(|| {
        crate::http::build(reqwest::blocking::Client::builder(), Duration::from_secs(7))
    });
    let http = crate::http::shared(&HTTP)?;
    let mut title = None;
    let mut candidates = game.cover.iter().cloned().collect::<Vec<_>>();
    if game.store == "ubisoft"
        && let Some(url) = crate::adapters::ubisoft_cover(game)
        && !candidates.contains(&url)
    {
        candidates.insert(0, url);
    }
    if game.store == "xbox"
        && game.id.len() == 12
        && (game.cover.is_none() || game.title == game.id)
        && let Ok(value) = json(
            http,
            &format!(
                "https://displaycatalog.mp.microsoft.com/v7.0/products?bigIds={}&market=US&languages=en-US",
                catalog::encode(&game.id)
            ),
        )
        && let Some(properties) = value.pointer("/Products/0/LocalizedProperties/0")
    {
        title = properties
            .get("ProductTitle")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        if let Some(images) = properties.get("Images").and_then(|v| v.as_array())
            && let Some(image) = images
                .iter()
                .find(|v| v.get("ImagePurpose").and_then(|s| s.as_str()) == Some("Poster"))
                .or_else(|| images.first())
                .and_then(|v| v.get("Uri"))
                .and_then(|v| v.as_str())
        {
            candidates.insert(
                0,
                if image.starts_with("//") {
                    format!("https:{image}")
                } else {
                    image.into()
                },
            );
        }
    }
    for url in candidates {
        if cancel.load(Ordering::Relaxed) {
            return Err("Artwork request superseded".into());
        }
        if let Ok(bytes) = image(&url, cancel) {
            return save(root, &key, &bytes, title.clone());
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    let provider_cover = match game.store.as_str() {
        "epic" | "epic_v2" => crate::details::epic_cover(http, game).ok(),
        "ea" => crate::details::ea_cover(http, game).ok(),
        _ => None,
    };
    if let Some(url) = provider_cover
        && let Ok(bytes) = image(&url, cancel)
    {
        return save(root, &key, &bytes, None);
    }
    if game.store == "steam"
        && let Some(url) = steam_portrait(http, &game.id)
        && let Ok(bytes) = image(&url, cancel)
    {
        return save(root, &key, &bytes, None);
    }
    // Header capsules are landscape fallbacks, after both portrait sources.
    if game.store == "steam"
        && game.id.bytes().all(|b| b.is_ascii_digit())
        && let Ok(bytes) = image(
            &format!(
                "https://cdn.cloudflare.steamstatic.com/steam/apps/{}/header.jpg",
                game.id
            ),
            cancel,
        )
    {
        return save(root, &key, &bytes, None);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    let product = (game.store == "steam")
        .then(|| crate::details::steam_product(http, &game.id).ok())
        .flatten();
    if let Some(url) = product
        .as_ref()
        .and_then(|data| data["header_image"].as_str())
        && let Ok(bytes) = image(url, cancel)
    {
        return save(root, &key, &bytes, None);
    }

    if let Some(lb_path) = game.metadata_launchbox_url.as_deref()
        && let Ok(covers) = crate::game_settings::search_launchbox_covers(&game.title, Some(lb_path))
        && let Some(first) = covers.first()
        && let Ok(bytes) = image(&first.image_url, cancel)
    {
        return save(root, &key, &bytes, None);
    }
    if game.store == "emulated" {
        let platform = crate::sideload::emulated_platform_hint(game);
        if let Some(url) = portraits::launchbox_title_url(&game.title, platform, cancel)
            && let Ok(bytes) = image(&url, cancel)
        {
            return save(root, &key, &bytes, None);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Artwork request superseded".into());
        }
        let _ = fs::write(missing, []);
        return Err("No matching cover artwork found".into());
    }
    let parent = if let Some(appid) = game.metadata_steam_appid {
        Some(appid.to_string())
    } else if game.store == "steam" {
        crate::details::steam_parent(&game.id, product.as_ref())
    } else if game.store != "media" {
        crate::details::matching_steam_app(http, &game.title)
    } else {
        None
    };
    if let Some(id) = &parent {
        let base = catalog::entry("steam", id, &game.title, Vec::new(), "steam");
        if let Some(art) = cached(&base, root) {
            return Ok(art);
        }
        let legacy =
            format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg");
        if let Some(bytes) = steam_portrait(http, id)
            .and_then(|url| image(&url, cancel).ok())
            .or_else(|| image(&legacy, cancel).ok())
        {
            return save(root, &key, &bytes, None);
        }
    }
    let steam_screenshot = |data: &Value| {
        data["screenshots"].as_array()?.first()?["path_full"]
            .as_str()
            .map(str::to_owned)
    };
    let screenshot = if game.store == "steam" {
        product.as_ref().and_then(steam_screenshot)
    } else if game.store != "media" {
        crate::details::store_screenshot(http, game)
    } else {
        None
    };
    let screenshot = screenshot.or_else(|| {
        let data = crate::details::steam_product(http, parent.as_deref()?).ok()?;
        steam_screenshot(&data)
    });
    if let Some(url) = screenshot
        && let Ok(bytes) = image(&url, cancel)
    {
        return save(root, &key, &bytes, None);
    }
    if game.store == "sideload"
        && let Some(url) = portraits::launchbox_title_url(&game.title, None, cancel)
        && let Ok(bytes) = image(&url, cancel)
    {
        return save(root, &key, &bytes, None);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    let _ = fs::write(missing, []);
    Err("No matching cover artwork found".into())
}
fn steam_portrait(http: &reqwest::blocking::Client, id: &str) -> Option<String> {
    let appid = id.parse::<u32>().ok()?;
    let input = serde_json::json!({"ids":[{"appid":appid}],"context":{"language":"english","country_code":"US"},"data_request":{"include_assets":true}});
    let data = json(
        http,
        &format!(
            "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}",
            catalog::encode(&input.to_string())
        ),
    )
    .ok()?;
    steam_portrait_url(&data, appid)
}

fn steam_portrait_url(data: &Value, appid: u32) -> Option<String> {
    let assets = data.pointer("/response/store_items/0/assets")?;
    let file = assets
        .get("library_capsule_2x")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            assets
                .get("library_capsule")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })?;
    let path = assets
        .get("asset_url_format")?
        .as_str()?
        .replace("${FILENAME}", file);
    path.starts_with(&format!("steam/apps/{appid}/"))
        .then(|| format!("https://shared.akamai.steamstatic.com/store_item_assets/{path}"))
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn json(http: &reqwest::blocking::Client, url: &str) -> Result<Value, String> {
    let response = http
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| "Artwork metadata unavailable")?;
    let bytes = crate::util::read_limited(response, 4 * 1024 * 1024)
        .map_err(|_| "Artwork metadata could not be read")?
        .ok_or("Artwork metadata is too large")?;
    serde_json::from_slice(&bytes).map_err(|_| "Artwork metadata is invalid".into())
}
fn thumbnail_url(url: &str) -> Result<reqwest::Url, String> {
    let mut parsed = reqwest::Url::parse(url).map_err(|_| "Invalid artwork URL")?;
    if parsed.host_str() == Some("store-images.s-microsoft.com") {
        microsoft_image_width(&mut parsed, "272");
    }
    Ok(parsed)
}

fn microsoft_image_width(url: &mut reqwest::Url, width: &str) {
    let pairs: Vec<_> = url
        .query_pairs()
        .filter(|(k, _)| !matches!(k.as_ref(), "w" | "h" | "q"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.set_query(None);
    url.query_pairs_mut()
        .extend_pairs(pairs)
        .append_pair("w", width);
}

pub fn xbox_viewer_url(source: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(source).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("store-images.s-microsoft.com") {
        return None;
    }
    microsoft_image_width(&mut url, "1920");
    url.query_pairs_mut().append_pair("q", "90");
    Some(url)
}

pub fn xbox_viewer_image(
    source: &str,
    cache: &Path,
    allow_download: bool,
) -> Option<Result<String, String>> {
    let url = xbox_viewer_url(source)?;
    Some((|| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        url.as_str().hash(&mut hash);
        let key = format!("{:016x}", hash.finish());
        let path = cache.join(format!("{key}.img"));
        if path.is_file() {
            return Ok(path.to_string_lossy().into());
        }
        if !allow_download || crate::http::network_disabled() {
            return Err("The full-size Xbox image is not cached".into());
        }
        let bytes = validated_image(remote_image(url, &AtomicBool::new(false))?)?;
        fs::create_dir_all(cache).map_err(|e| e.to_string())?;
        save(cache, &key, &bytes, None).map(|image| image.path)
    })())
}

fn image(url: &str, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    let mut bytes = Vec::new();
    if Path::new(url).is_file() {
        fs::File::open(url)
            .map_err(|e| e.to_string())?
            .take(6 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    } else {
        let parsed = thumbnail_url(url)?;
        if parsed.scheme() != "https"
            || parsed
                .host_str()
                .is_none_or(|h| h == "localhost" || h.parse::<std::net::IpAddr>().is_ok())
        {
            return Err("Unsupported artwork URL".into());
        }
        bytes = remote_image(parsed, cancel)?;
    }
    validated_image(bytes)
}

fn validated_image(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.len() > 6 * 1024 * 1024
        || !(bytes.starts_with(b"\xff\xd8\xff")
            || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
            || bytes.starts_with(b"GIF8")
            || bytes.get(4..12) == Some(b"ftypavif")
            || bytes.get(4..12) == Some(b"ftypavis"))
    {
        return Err("Invalid cover image".into());
    }
    Ok(bytes)
}

/// Dropping a timed-out polling reference keeps the request alive; dropping the
/// owned future when cancelled aborts the connection, including a pending send.
fn remote_image(url: reqwest::Url, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    remote_bytes(url, cancel, 6 * 1024 * 1024)
}

fn remote_json(url: &str, cancel: &AtomicBool) -> Result<Value, String> {
    let url = reqwest::Url::parse(url).map_err(|_| "Invalid artwork metadata URL")?;
    let bytes = remote_bytes(url, cancel, 4 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).map_err(|_| "Artwork metadata is invalid".into())
}

fn remote_bytes(url: reqwest::Url, cancel: &AtomicBool, limit: usize) -> Result<Vec<u8>, String> {
    struct Transport {
        runtime: tokio::runtime::Runtime,
        client: reqwest::Client,
    }
    static HTTP: std::sync::LazyLock<Result<Transport, String>> = std::sync::LazyLock::new(|| {
        Ok(Transport {
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(7))
                .connect_timeout(Duration::from_secs(3))
                .user_agent(crate::http::USER_AGENT)
                .build()
                .map_err(|e| e.to_string())?,
        })
    });
    let http = HTTP.as_ref().map_err(Clone::clone)?;
    http.runtime.block_on(async {
        let mut request = Box::pin(async {
            let request = http.client.get(url);
            let mut response = request
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|_| "Cover unavailable")?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| "Cover could not be read")?
            {
                bytes.extend_from_slice(&chunk);
                if bytes.len() > limit {
                    return Err("Artwork response is too large".into());
                }
            }
            Ok(bytes)
        });
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Artwork request superseded".into());
            }
            if let Ok(result) = tokio::time::timeout(Duration::from_millis(20), &mut request).await
            {
                return result;
            }
        }
    })
}
fn save(root: &Path, key: &str, bytes: &[u8], title: Option<String>) -> Result<Artwork, String> {
    let path: PathBuf = root.join(format!("{key}.img"));
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist(&path).map_err(|e| e.to_string())?;
    if let Some(title) = &title {
        let _ = crate::storage::write_json(
            &root.join(format!("{key}.json")),
            &serde_json::json!({"title":title}),
        );
    }
    Ok(Artwork {
        path: path.to_string_lossy().into(),
        title,
    })
}

fn steam_appid_for_hero(game: &LibraryGame) -> Option<String> {
    if let Some(appid) = game.metadata_steam_appid {
        return Some(appid.to_string());
    }
    if game.store == "steam" && !game.id.is_empty() && game.id.bytes().all(|b| b.is_ascii_digit()) {
        return Some(game.id.clone());
    }
    None
}

fn scan_steam_hero_dir(dir: &Path, out: &mut HeroAssets) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            subdirs.push(path);
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if out.hero.is_none()
            && matches!(
                lower.as_str(),
                "library_hero.jpg" | "library_hero.jpeg" | "library_hero.png" | "library_hero.webp"
            )
        {
            out.hero = Some(path.to_string_lossy().into_owned());
        } else if out.logo.is_none() && matches!(lower.as_str(), "logo.png" | "logo.webp") {
            out.logo = Some(path.to_string_lossy().into_owned());
        }
    }
    if out.hero.is_some() && out.logo.is_some() {
        return;
    }
    for sub in subdirs {
        let Ok(nested) = fs::read_dir(sub) else {
            continue;
        };
        for entry in nested.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if out.hero.is_none()
                && matches!(
                    lower.as_str(),
                    "library_hero.jpg"
                        | "library_hero.jpeg"
                        | "library_hero.png"
                        | "library_hero.webp"
                )
            {
                out.hero = Some(path.to_string_lossy().into_owned());
            } else if out.logo.is_none() && matches!(lower.as_str(), "logo.png" | "logo.webp") {
                out.logo = Some(path.to_string_lossy().into_owned());
            }
        }
        if out.hero.is_some() && out.logo.is_some() {
            break;
        }
    }
}

fn find_local_steam_hero_assets(steam_roots: &[PathBuf], appid: &str) -> HeroAssets {
    let mut assets = HeroAssets::default();
    for root in steam_roots {
        let dir = root.join("appcache").join("librarycache").join(appid);
        if dir.is_dir() {
            scan_steam_hero_dir(&dir, &mut assets);
            if assets.hero.is_some() && assets.logo.is_some() {
                break;
            }
        }
    }
    assets
}

fn local_steam_roots(game: &LibraryGame) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for inst in &game.installations {
        if let Some(root) = crate::runtime::steam_client_root(Path::new(&inst.library))
            && !roots.contains(&root)
        {
            roots.push(root);
        }
    }
    for source in crate::platform::local_sources() {
        let path = PathBuf::from(source.path);
        if !roots.contains(&path) {
            roots.push(path);
        }
    }
    roots
}

fn cached_or_fetch_hero_file(
    heroes_dir: &Path,
    filename: &str,
    url: &str,
    cancel: &AtomicBool,
) -> Option<String> {
    let path = heroes_dir.join(filename);
    if path.is_file() {
        return Some(path.to_string_lossy().into_owned());
    }
    if crate::http::network_disabled() || cancel.load(Ordering::Relaxed) {
        return None;
    }
    let missing = heroes_dir.join(format!("{filename}.missing"));
    if fs::metadata(&missing)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|d| d < Duration::from_secs(86400))
    {
        return None;
    }
    if fs::create_dir_all(heroes_dir).is_err() {
        return None;
    }
    match image(url, cancel) {
        Ok(bytes) => {
            if let Ok(mut temp) = tempfile::NamedTempFile::new_in(heroes_dir)
                && temp.write_all(&bytes).is_ok()
                && temp.persist(&path).is_ok()
            {
                return Some(path.to_string_lossy().into_owned());
            }
            None
        }
        Err(_) => {
            if !cancel.load(Ordering::Relaxed) {
                let _ = fs::write(&missing, []);
            }
            None
        }
    }
}

fn hero_cache_stem(game: &LibraryGame) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    game.key.hash(&mut hash);
    game.metadata_steam_appid.hash(&mut hash);
    "hero-v2".hash(&mut hash);
    format!("{:016x}", hash.finish())
}

fn cached_steam_match(heroes_dir: &Path, key: &str, game: &LibraryGame) -> Option<String> {
    let marker = heroes_dir.join(format!("{key}-steam.txt"));
    if let Ok(text) = fs::read_to_string(&marker) {
        let trimmed = text.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if crate::http::network_disabled() || game.title.trim().is_empty() {
        return None;
    }
    static HTTP: crate::http::Shared = std::sync::LazyLock::new(|| {
        crate::http::build(reqwest::blocking::Client::builder(), Duration::from_secs(7))
    });
    let http = crate::http::shared(&HTTP).ok()?;
    let found = crate::details::matching_steam_app(http, &game.title);
    let _ = fs::create_dir_all(heroes_dir);
    let _ = fs::write(&marker, found.as_deref().unwrap_or(""));
    found
}

pub fn hero_assets(game: &LibraryGame, root: &Path) -> HeroAssets {
    let heroes_dir = root.join("heroes");
    let cancel = AtomicBool::new(false);

    if let Some(appid) = steam_appid_for_hero(game) {
        let mut assets = find_local_steam_hero_assets(&local_steam_roots(game), &appid);
        if assets.hero.is_none() {
            let url = format!(
                "https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/library_hero.jpg"
            );
            assets.hero = cached_or_fetch_hero_file(
                &heroes_dir,
                &format!("{appid}-hero.img"),
                &url,
                &cancel,
            );
        }
        if assets.logo.is_none() {
            let url = format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/logo.png");
            assets.logo = cached_or_fetch_hero_file(
                &heroes_dir,
                &format!("{appid}-logo.img"),
                &url,
                &cancel,
            );
        }
        return assets;
    }

    let key = hero_cache_stem(game);
    let hero_file = format!("{key}-hero.img");
    let logo_file = format!("{key}-logo.img");
    let mut assets = HeroAssets {
        hero: heroes_dir
            .join(&hero_file)
            .is_file()
            .then(|| heroes_dir.join(&hero_file).to_string_lossy().into_owned()),
        logo: heroes_dir
            .join(&logo_file)
            .is_file()
            .then(|| heroes_dir.join(&logo_file).to_string_lossy().into_owned()),
    };
    if assets.hero.is_some() && assets.logo.is_some() {
        return assets;
    }
    if crate::http::network_disabled() {
        return assets;
    }

    static HTTP: crate::http::Shared = std::sync::LazyLock::new(|| {
        crate::http::build(reqwest::blocking::Client::builder(), Duration::from_secs(7))
    });
    if let Ok(http) = crate::http::shared(&HTTP) {
        let (store_hero, store_logo) = match game.store.as_str() {
            "xbox" => crate::details::xbox_hero_assets(http, game),
            "epic" | "epic_v2" => crate::details::epic_hero_assets(http, game),
            "gog" => crate::details::gog_hero_assets(http, game),
            _ => (None, None),
        };
        if assets.hero.is_none()
            && let Some(url) = store_hero
        {
            assets.hero = cached_or_fetch_hero_file(&heroes_dir, &hero_file, &url, &cancel);
        }
        if assets.logo.is_none()
            && let Some(url) = store_logo
        {
            assets.logo = cached_or_fetch_hero_file(&heroes_dir, &logo_file, &url, &cancel);
        }
    }

    if (assets.hero.is_none() || assets.logo.is_none())
        && !matches!(game.store.as_str(), "emulated" | "media")
        && let Some(appid) = cached_steam_match(&heroes_dir, &key, game)
    {
        let local = find_local_steam_hero_assets(&local_steam_roots(game), &appid);
        if assets.hero.is_none() {
            assets.hero = local.hero.or_else(|| {
                let url = format!(
                    "https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/library_hero.jpg"
                );
                cached_or_fetch_hero_file(&heroes_dir, &hero_file, &url, &cancel)
            });
        }
        if assets.logo.is_none() {
            assets.logo = local.logo.or_else(|| {
                let url =
                    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/logo.png");
                cached_or_fetch_hero_file(&heroes_dir, &logo_file, &url, &cancel)
            });
        }
    }

    if (assets.hero.is_none() || assets.logo.is_none())
        && matches!(game.store.as_str(), "emulated" | "sideload" | "epic" | "epic_v2" | "xbox" | "gog" | "ea" | "ubisoft" | "wargaming")
    {
        let platform = (game.store == "emulated")
            .then(|| crate::sideload::emulated_platform_hint(game))
            .flatten();
        let (lb_hero, lb_logo) = portraits::launchbox_hero_and_logo(&game.title, platform, &cancel);
        if assets.hero.is_none()
            && let Some(url) = lb_hero
        {
            assets.hero = cached_or_fetch_hero_file(&heroes_dir, &hero_file, &url, &cancel);
        }
        if assets.logo.is_none()
            && let Some(url) = lb_logo
        {
            assets.logo = cached_or_fetch_hero_file(&heroes_dir, &logo_file, &url, &cancel);
        }
    }

    assets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artwork_metadata_requests_need_no_authentication() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/metadata", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /metadata HTTP/1.1\r\n"));
            assert!(!request.to_lowercase().contains("authorization:"));
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"success\":true}").unwrap();
        });
        let data = remote_json(&url, &AtomicBool::new(false)).unwrap();
        assert_eq!(data["success"], true);
        server.join().unwrap();
    }

    #[test]
    fn obsolete_request_aborts_while_waiting_for_http_headers() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = reqwest::Url::parse(&format!(
            "http://{}/pending",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let (received, wait_received) = std::sync::mpsc::channel();
        let (release, wait_release) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 2048];
            // Any request bytes prove the client is waiting for headers.
            let _ = stream.read(&mut buffer).unwrap();
            received.send(()).unwrap();
            let _ = wait_release.recv_timeout(Duration::from_secs(5));
        });
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let (done, wait_done) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            done.send(remote_image(url, &worker_cancel)).unwrap();
        });
        wait_received.recv_timeout(Duration::from_secs(5)).unwrap();
        cancel.store(true, Ordering::Relaxed);
        let result = wait_done
            .recv_timeout(Duration::from_millis(500))
            .expect("cancel must not wait for HTTP timeout");
        assert!(result.unwrap_err().contains("superseded"));
        release.send(()).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn thumbnail_dimensions_replace_duplicate_parameters_and_cancel_does_not_poison_cache() {
        let url = thumbnail_url("https://store-images.s-microsoft.com/image/test?w=1920&h=1080&w=384&q=90&mode=letterbox").unwrap();
        let pairs: Vec<_> = url.query_pairs().collect();
        assert_eq!(pairs.iter().filter(|(k, _)| k == "w").count(), 1);
        assert!(pairs.iter().any(|(k, v)| k == "w" && v == "272"));
        assert!(!pairs.iter().any(|(k, _)| k == "h"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not-created");
        let game = catalog::entry("xbox", "TEST", "Fixture", vec![], "fixture");
        assert!(fetch_cancelable(&game, &path, &AtomicBool::new(true)).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn steam_portraits_use_declared_asset_names_and_ignore_empty_high_resolution_slots() {
        let data = serde_json::json!({"response":{"store_items":[{"assets":{
            "asset_url_format":"steam/apps/319510/${FILENAME}?t=123",
            "library_capsule_2x":"", "library_capsule":"portrait.png"
        }}]}});
        let url = steam_portrait_url(&data, 319510).unwrap();
        assert!(url.ends_with("/319510/portrait.png?t=123"));
        assert!(steam_portrait_url(&data, 42).is_none());
    }

    #[test]
    fn local_cover_takes_priority_over_download_and_missing_caches() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("library_600x900.jpg");
        fs::write(&local, b"\xff\xd8\xfflocal portrait").unwrap();
        let mut game = catalog::entry("steam", "3527290", "PEAK", vec![], "steam");
        game.cover = Some(local.to_string_lossy().into_owned());
        let key = stem(&game);
        fs::write(dir.path().join(format!("{key}.missing")), []).unwrap();
        fs::write(dir.path().join(format!("{key}.img")), b"old header").unwrap();
        assert_eq!(
            fetch(&game, dir.path()).unwrap().path,
            local.to_string_lossy()
        );
    }

    #[test]
    fn finds_local_steam_hero_and_logo_in_flat_and_hashed_subdirectories() {
        let dir = tempfile::tempdir().unwrap();
        let flat = dir.path().join("appcache/librarycache/881100");
        fs::create_dir_all(&flat).unwrap();
        fs::write(flat.join("library_hero_blur.jpg"), b"blur").unwrap();
        fs::write(flat.join("library_hero.jpg"), b"hero").unwrap();
        fs::write(flat.join("logo.png"), b"logo").unwrap();

        let found = find_local_steam_hero_assets(&[dir.path().to_path_buf()], "881100");
        assert!(found.hero.as_deref().unwrap().ends_with("library_hero.jpg"));
        assert!(found.logo.as_deref().unwrap().ends_with("logo.png"));

        let hashed_hero = dir.path().join("appcache/librarycache/892970/aaaa1111");
        let hashed_logo = dir.path().join("appcache/librarycache/892970/bbbb2222");
        fs::create_dir_all(&hashed_hero).unwrap();
        fs::create_dir_all(&hashed_logo).unwrap();
        fs::write(hashed_hero.join("library_hero_blur.jpg"), b"blur").unwrap();
        fs::write(hashed_hero.join("library_hero.jpg"), b"hero").unwrap();
        fs::write(hashed_logo.join("logo.png"), b"logo").unwrap();

        let hashed = find_local_steam_hero_assets(&[dir.path().to_path_buf()], "892970");
        assert!(hashed.hero.as_deref().unwrap().ends_with("aaaa1111/library_hero.jpg"));
        assert!(hashed.logo.as_deref().unwrap().ends_with("bbbb2222/logo.png"));
    }

    #[test]
    fn non_steam_hero_parsers_extract_hero_and_logo_urls() {
        let xbox = serde_json::json!({"Products":[{"LocalizedProperties":[{"Images":[
            {"ImagePurpose":"Poster","Uri":"//img.xbox/poster.jpg"},
            {"ImagePurpose":"SuperHeroArt","Uri":"//img.xbox/hero.jpg"},
            {"ImagePurpose":"Logo","Uri":"//img.xbox/logo.png"}
        ]}]}]});
        let (xh, xl) = crate::details::xbox_hero_from_catalog(&xbox);
        assert_eq!(xh.as_deref(), Some("https://img.xbox/hero.jpg"));
        assert_eq!(xl.as_deref(), Some("https://img.xbox/logo.png"));

        let epic = serde_json::json!({"keyImages":[
            {"type":"OfferImageTall","url":"https://cdn.epic/tall.jpg"},
            {"type":"DieselGameBoxWide","url":"https://cdn.epic/wide.jpg"},
            {"type":"DieselGameBoxLogo","url":"https://cdn.epic/logo.png"}
        ]});
        let (eh, el) = crate::details::epic_hero_from_offer(&epic);
        assert_eq!(eh.as_deref(), Some("https://cdn.epic/wide.jpg"));
        assert_eq!(el.as_deref(), Some("https://cdn.epic/logo.png"));
    }
}
