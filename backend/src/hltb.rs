use crate::{storage, util};
use reqwest::blocking::Client;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DEFAULT_BASE_URL: &str = "https://howlongtobeat.com";
const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const TOKEN_TTL: Duration = Duration::from_secs(10 * 60);
const CACHE_TTL_SECS: u64 = 30 * 86_400;
const NOT_FOUND_RETRY_SECS: u64 = 7 * 86_400;
const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchKind {
    #[default]
    Exact,
    Close,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HltbOverride {
    Game { id: u64 },
    None,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HltbEntry {
    pub game_id: u64,
    pub game_name: String,
    pub main_story: f64,
    pub main_extra: f64,
    pub completionist: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_styles: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    #[serde(default)]
    pub match_kind: MatchKind,
}

impl HltbEntry {
    pub fn has_times(&self) -> bool {
        self.main_story > 0.0
            || self.main_extra > 0.0
            || self.completionist > 0.0
            || self.all_styles.is_some_and(|h| h > 0.0)
    }

    pub fn compact_label(&self) -> Option<String> {
        let mut parts = Vec::with_capacity(2);
        if self.main_story > 0.0 {
            parts.push(format!("Main {}", format_hours(self.main_story)));
        }
        if self.main_extra > 0.0 {
            parts.push(format!("Extra {}", format_hours(self.main_extra)));
        } else if self.completionist > 0.0 && parts.len() < 2 {
            parts.push(format!("100% {}", format_hours(self.completionist)));
        }
        if parts.is_empty()
            && let Some(all) = self.all_styles.filter(|&h| h > 0.0)
        {
            parts.push(format!("Avg {}", format_hours(all)));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    pub fn tooltip_text(&self) -> String {
        let mut lines = Vec::new();
        if self.game_name.is_empty() {
            lines.push("HowLongToBeat".to_owned());
        } else {
            lines.push(format!("HowLongToBeat · {}", self.game_name));
        }
        if self.main_story > 0.0 {
            lines.push(format!("Main Story: {}", format_hours(self.main_story)));
        }
        if self.main_extra > 0.0 {
            lines.push(format!("Main + Extra: {}", format_hours(self.main_extra)));
        }
        if self.completionist > 0.0 {
            lines.push(format!(
                "Completionist: {}",
                format_hours(self.completionist)
            ));
        }
        if let Some(all) = self.all_styles.filter(|&h| h > 0.0) {
            lines.push(format!("All Styles: {}", format_hours(all)));
        }
        lines.join("\n")
    }
}

pub fn format_hours(hours: f64) -> String {
    if !hours.is_finite() || hours <= 0.0 {
        return "0m".into();
    }
    if hours < 1.0 {
        let mins = (hours * 60.0).round().max(1.0) as u64;
        return format!("{mins}m");
    }
    if hours < 10.0 {
        let half = (hours * 2.0).round() / 2.0;
        if (half.fract()).abs() < 0.01 {
            format!("{half:.0}h")
        } else {
            format!("{half:.1}h")
        }
    } else {
        format!("{:.0}h", hours.round())
    }
}

fn de_year<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i32>, D::Error> {
    let value = Value::deserialize(d)?;
    let year = match &value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    Ok(year
        .filter(|y| (1950..=2200).contains(y))
        .map(|y| y as i32))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    #[serde(default)]
    pub game_id: u64,
    #[serde(default)]
    pub game_name: String,
    #[serde(default)]
    pub game_type: Option<String>,
    #[serde(default)]
    pub game_image: Option<String>,
    #[serde(default)]
    pub comp_main: Option<f64>,
    #[serde(default)]
    pub comp_plus: Option<f64>,
    #[serde(default)]
    pub comp_100: Option<f64>,
    #[serde(default)]
    pub comp_all: Option<f64>,
    #[serde(default, deserialize_with = "de_year")]
    pub release_world: Option<i32>,
    #[serde(default)]
    pub game_alias: Option<String>,
}

impl SearchHit {
    fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.game_name.as_str())
            .chain(self.game_alias.as_deref().unwrap_or("").split(','))
            .map(str::trim)
            .filter(|n| !n.is_empty())
    }

    pub fn is_game(&self) -> bool {
        self.game_type
            .as_deref()
            .is_none_or(|t| t.is_empty() || t == "game")
    }

    pub fn to_entry(&self, match_kind: MatchKind) -> HltbEntry {
        entry_from_hit(DEFAULT_BASE_URL, self, match_kind)
    }
}

pub fn seconds_to_hours(seconds: Option<f64>) -> f64 {
    match seconds {
        Some(s) if s.is_finite() && s > 0.0 => s / 3600.0,
        _ => 0.0,
    }
}

fn fold_diacritic(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => {
            'a'
        }
        'ç' | 'ć' | 'č' | 'Ç' | 'Ć' | 'Č' => 'c',
        'ď' | 'đ' | 'Ď' | 'Đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ł' | 'Ł' => 'l',
        'ñ' | 'ń' | 'ň' | 'Ñ' | 'Ń' | 'Ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ř' | 'Ř' => 'r',
        'ś' | 'š' | 'ş' | 'Ś' | 'Š' | 'Ş' => 's',
        'ť' | 'ț' | 'Ť' | 'Ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => 'y',
        'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => 'z',
        other => other,
    }
}

fn is_combining_mark(ch: char) -> bool {
    matches!(ch as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0xFE20..=0xFE2F)
}

pub fn normalize_title(value: &str) -> String {
    let folded: String = value
        .chars()
        .filter(|c| !is_combining_mark(*c))
        .map(fold_diacritic)
        .collect();
    crate::catalog::title_key(&folded)
}

pub fn search_terms(title: &str) -> Vec<String> {
    title
        .split(|c: char| !c.is_alphanumeric() && !is_combining_mark(c))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn pick_match<'a>(
    title: &str,
    year: Option<i32>,
    results: &'a [SearchHit],
) -> Option<(&'a SearchHit, MatchKind)> {
    let games: Vec<&SearchHit> = results.iter().filter(|hit| hit.is_game()).collect();
    let pool: Vec<&SearchHit> = if games.is_empty() {
        results.iter().collect()
    } else {
        games
    };
    let needle = normalize_title(title);
    if needle.is_empty() {
        return None;
    }
    let any_name = |hit: &SearchHit, pred: &dyn Fn(&str) -> bool| {
        hit.names()
            .map(normalize_title)
            .any(|name| !name.is_empty() && pred(&name))
    };
    let near = |hit: &SearchHit| match (year, hit.release_world) {
        (Some(y), Some(h)) => (y - h).abs() <= 1,
        _ => true,
    };
    let exact: Vec<&SearchHit> = pool
        .iter()
        .copied()
        .filter(|hit| any_name(hit, &|n| n == needle))
        .collect();
    if let Some(hit) = exact.iter().find(|h| near(h)).or(exact.first()) {
        return Some((hit, MatchKind::Exact));
    }
    let close = |pred: &dyn Fn(&str) -> bool| {
        pool.iter()
            .copied()
            .find(|hit| near(hit) && any_name(hit, pred))
    };
    close(&|n| n.starts_with(&needle) || needle.starts_with(n))
        .or_else(|| close(&|n| n.contains(&needle) || needle.contains(n)))
        .map(|hit| (hit, MatchKind::Close))
}

fn entry_from_hit(base: &str, hit: &SearchHit, match_kind: MatchKind) -> HltbEntry {
    let base = base.trim_end_matches('/');
    let all_styles = seconds_to_hours(hit.comp_all);
    HltbEntry {
        game_id: hit.game_id,
        game_name: hit.game_name.clone(),
        main_story: seconds_to_hours(hit.comp_main),
        main_extra: seconds_to_hours(hit.comp_plus),
        completionist: seconds_to_hours(hit.comp_100),
        all_styles: (all_styles > 0.0).then_some(all_styles),
        release_year: hit.release_world,
        web_url: (hit.game_id != 0).then(|| format!("{base}/game/{}", hit.game_id)),
        match_kind,
    }
}

pub fn parse_game_page(base: &str, html: &str) -> Option<HltbEntry> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("script#__NEXT_DATA__").ok()?;
    let script = document.select(&selector).next()?;
    let raw: String = script.text().collect();
    let data: Value = serde_json::from_str(&raw).ok()?;
    let game = data.pointer("/props/pageProps/game/data/game/0")?;
    let hit: SearchHit = serde_json::from_value(game.clone()).ok()?;
    (hit.game_id != 0).then(|| entry_from_hit(base, &hit, MatchKind::Manual))
}

pub fn release_year(released: &str) -> Option<i32> {
    let trimmed = released.trim();
    if trimmed.len() >= 4
        && let Ok(year) = trimmed[..4].parse::<i32>()
        && (1950..=2200).contains(&year)
    {
        return Some(year);
    }
    trimmed
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| part.len() == 4)
        .find_map(|part| part.parse::<i32>().ok().filter(|y| (1950..=2200).contains(y)))
}

struct TokenParts {
    token: String,
    hp_key: Option<String>,
    hp_val: Option<String>,
}

struct SearchToken {
    parts: TokenParts,
    fetched_at: Instant,
}

pub struct HltbClient {
    base_url: String,
    http: Client,
    token: Mutex<Option<SearchToken>>,
}

impl HltbClient {
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, String> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .user_agent(BROWSER_UA)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            http,
            token: Mutex::new(None),
        })
    }

    fn fetch_token(&self, force: bool) -> Result<Option<TokenParts>, String> {
        {
            let guard = self.token.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(t) = guard.as_ref()
                && !force
                && t.fetched_at.elapsed() < TOKEN_TTL
            {
                return Ok(Some(TokenParts {
                    token: t.parts.token.clone(),
                    hp_key: t.parts.hp_key.clone(),
                    hp_val: t.parts.hp_val.clone(),
                }));
            }
        }
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let response = self
            .http
            .get(format!("{}/api/search/site/init?t={now_ms}", self.base_url))
            .header("User-Agent", BROWSER_UA)
            .header("Accept", "application/json")
            .header("Origin", &self.base_url)
            .header("Referer", format!("{}/", self.base_url))
            .send()
            .map_err(|e| format!("HowLongToBeat is unreachable: {e}"))?;
        let status = response.status().as_u16();
        let bytes = util::read_limited(response, MAX_RESPONSE_BYTES)
            .map_err(|e| e.to_string())?
            .ok_or("HowLongToBeat init response too large")?;
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let text = |key: &str| {
            body.get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let Some(token) = text("token").filter(|_| status == 200) else {
            *self.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(None);
        };
        let (hp_key, hp_val) = (text("hpKey"), text("hpVal"));
        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchToken {
            parts: TokenParts {
                token: token.clone(),
                hp_key: hp_key.clone(),
                hp_val: hp_val.clone(),
            },
            fetched_at: Instant::now(),
        });
        Ok(Some(TokenParts {
            token,
            hp_key,
            hp_val,
        }))
    }

    fn search_once(
        &self,
        terms: &[String],
        force_token: bool,
    ) -> Result<(u16, Option<Vec<SearchHit>>), String> {
        let Some(TokenParts {
            token,
            hp_key,
            hp_val,
        }) = self.fetch_token(force_token)?
        else {
            return Ok((0, None));
        };
        let mut payload = json!({
            "searchType": "games",
            "searchTerms": terms,
            "searchPage": 1,
            "size": 10,
            "searchOptions": {
                "games": {
                    "userId": 0,
                    "platform": "",
                    "sortCategory": "popular",
                    "rangeCategory": "main",
                    "rangeTime": { "min": null, "max": null },
                    "gameplay": { "perspective": "", "flow": "", "genre": "", "difficulty": "" },
                    "year": "",
                    "modifier": ""
                },
                "users": { "sortCategory": "postcount" },
                "lists": { "sortCategory": "follows" },
                "filter": "",
                "sort": 0,
                "randomizer": 0
            },
            "useCache": true
        });
        let honeypot = hp_key.zip(hp_val);
        if let Some((k, v)) = &honeypot {
            payload[k] = Value::String(v.clone());
        }
        let mut request = self
            .http
            .post(format!("{}/api/search/site", self.base_url))
            .header("User-Agent", BROWSER_UA)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("Origin", &self.base_url)
            .header("Referer", format!("{}/", self.base_url))
            .header("x-auth-token", &token)
            .body(payload.to_string());
        if let Some((k, v)) = &honeypot {
            request = request.header("x-hp-key", k).header("x-hp-val", v);
        }
        let response = request
            .send()
            .map_err(|e| format!("HowLongToBeat search failed: {e}"))?;
        let status = response.status().as_u16();
        let bytes = util::read_limited(response, MAX_RESPONSE_BYTES)
            .map_err(|e| e.to_string())?
            .ok_or("HowLongToBeat search response too large")?;
        let hits = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.get("data").cloned())
            .and_then(|d| serde_json::from_value::<Vec<SearchHit>>(d).ok());
        Ok((status, hits))
    }

    pub fn search(&self, title: &str) -> Result<Vec<SearchHit>, String> {
        if crate::http::network_disabled() {
            return Err("Networking is disabled".into());
        }
        let terms = search_terms(title);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut result = self.search_once(&terms, false)?;
        if result.0 == 401 || result.0 == 403 {
            *self.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
            result = self.search_once(&terms, true)?;
        }
        let (status, hits) = result;
        let mut hits = hits
            .filter(|_| status == 200)
            .ok_or_else(|| format!("HowLongToBeat did not answer the search ({status})"))?;
        hits.retain(|h| h.game_id != 0);
        hits.sort_by_key(|h| !h.is_game());
        Ok(hits)
    }

    pub fn by_id(&self, game_id: u64) -> Result<Option<HltbEntry>, String> {
        if crate::http::network_disabled() {
            return Err("Networking is disabled".into());
        }
        if game_id == 0 {
            return Ok(None);
        }
        let response = self
            .http
            .get(format!("{}/game/{game_id}", self.base_url))
            .header("User-Agent", BROWSER_UA)
            .header(
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("Referer", format!("{}/", self.base_url))
            .send()
            .map_err(|e| format!("HowLongToBeat game page failed: {e}"))?;
        let status = response.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if status != 200 {
            return Err(format!("HowLongToBeat answered {status}"));
        }
        let bytes = util::read_limited(response, MAX_RESPONSE_BYTES)
            .map_err(|e| e.to_string())?
            .ok_or("HowLongToBeat page too large")?;
        let html = String::from_utf8_lossy(&bytes);
        Ok(parse_game_page(&self.base_url, &html))
    }

    pub fn lookup(
        &self,
        title: &str,
        year: Option<i32>,
        override_: Option<&HltbOverride>,
    ) -> Result<Option<HltbEntry>, String> {
        match override_ {
            Some(HltbOverride::None) => Ok(None),
            Some(HltbOverride::Game { id }) => self.by_id(*id),
            None => {
                let hits = self.search(title)?;
                Ok(pick_match(title, year, &hits)
                    .filter(|(hit, _)| hit.game_id != 0)
                    .map(|(hit, kind)| entry_from_hit(&self.base_url, hit, kind)))
            }
        }
    }
}

fn shared_client() -> Result<&'static HltbClient, String> {
    static CLIENT: LazyLock<Result<HltbClient, String>> =
        LazyLock::new(|| HltbClient::with_base_url(DEFAULT_BASE_URL));
    CLIENT.as_ref().map_err(Clone::clone)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedRecord {
    checked_at: u64,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    override_id: Option<u64>,
    entry: Option<HltbEntry>,
}

fn cache_path(cache_root: &Path, game_key: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    ("hltb-v1", game_key).hash(&mut hasher);
    cache_root
        .join("hltb")
        .join(format!("{:016x}.json", hasher.finish()))
}

fn read_record(path: &Path) -> Option<CachedRecord> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn record_matches(record: &CachedRecord, title: &str, override_: Option<&HltbOverride>) -> bool {
    match override_ {
        Some(HltbOverride::Game { id }) => record.override_id == Some(*id),
        Some(HltbOverride::None) => false,
        None => record.override_id.is_none() && normalize_title(&record.title) == normalize_title(title),
    }
}

fn record_fresh(record: &CachedRecord, now: u64) -> bool {
    let ttl = if record.entry.is_some() {
        CACHE_TTL_SECS
    } else {
        NOT_FOUND_RETRY_SECS
    };
    now.saturating_sub(record.checked_at) < ttl
}

pub fn cached(
    cache_root: &Path,
    game_key: &str,
    title: &str,
    override_: Option<&HltbOverride>,
) -> Option<Option<HltbEntry>> {
    if matches!(override_, Some(HltbOverride::None)) {
        return Some(None);
    }
    let record = read_record(&cache_path(cache_root, game_key))?;
    if !record_matches(&record, title, override_) {
        return None;
    }
    let now = util::unix_now();
    if record_fresh(&record, now) || crate::http::network_disabled() {
        return Some(record.entry);
    }
    None
}

pub fn get_or_fetch_with_client(
    client: &HltbClient,
    cache_root: &Path,
    game_key: &str,
    title: &str,
    year: Option<i32>,
    override_: Option<&HltbOverride>,
    force_refresh: bool,
) -> Result<Option<HltbEntry>, String> {
    if matches!(override_, Some(HltbOverride::None)) {
        return Ok(None);
    }
    let trimmed = title.trim();
    if trimmed.is_empty() && override_.is_none() {
        return Ok(None);
    }
    let path = cache_path(cache_root, game_key);
    let existing = read_record(&path).filter(|record| record_matches(record, trimmed, override_));
    let now = util::unix_now();
    if !force_refresh
        && let Some(record) = &existing
        && record_fresh(record, now)
    {
        return Ok(record.entry.clone());
    }
    if crate::http::network_disabled() {
        return Ok(existing.and_then(|record| record.entry));
    }
    match client.lookup(trimmed, year, override_) {
        Ok(found) => {
            let entry = found.or_else(|| {
                matches!(override_, Some(HltbOverride::Game { .. }))
                    .then(|| existing.as_ref().and_then(|r| r.entry.clone()))
                    .flatten()
            });
            let record = CachedRecord {
                checked_at: now,
                title: trimmed.to_owned(),
                override_id: match override_ {
                    Some(HltbOverride::Game { id }) => Some(*id),
                    _ => None,
                },
                entry: entry.clone(),
            };
            let _ = storage::write_json(&path, &record);
            Ok(entry)
        }
        Err(error) => {
            if !force_refresh
                && let Some(record) = existing
            {
                return Ok(record.entry);
            }
            Err(error)
        }
    }
}

pub fn get_or_fetch(
    cache_root: &Path,
    game_key: &str,
    title: &str,
    year: Option<i32>,
    override_: Option<&HltbOverride>,
    force_refresh: bool,
) -> Result<Option<HltbEntry>, String> {
    if matches!(override_, Some(HltbOverride::None)) {
        return Ok(None);
    }
    let path = cache_path(cache_root, game_key);
    let trimmed = title.trim();
    let existing = read_record(&path).filter(|record| record_matches(record, trimmed, override_));
    if !force_refresh
        && let Some(record) = &existing
        && record_fresh(record, util::unix_now())
    {
        return Ok(record.entry.clone());
    }
    if crate::http::network_disabled() {
        return Ok(existing.and_then(|record| record.entry));
    }
    let client = shared_client()?;
    get_or_fetch_with_client(
        client,
        cache_root,
        game_key,
        trimmed,
        year,
        override_,
        force_refresh,
    )
}

pub fn search(query: &str) -> Result<Vec<SearchHit>, String> {
    let client = shared_client()?;
    client.search(query)
}

pub fn save_manual_hit(
    cache_root: &Path,
    game_key: &str,
    title: &str,
    hit: &SearchHit,
) -> Result<HltbEntry, String> {
    let entry = hit.to_entry(MatchKind::Manual);
    let record = CachedRecord {
        checked_at: util::unix_now(),
        title: title.trim().to_owned(),
        override_id: Some(hit.game_id),
        entry: Some(entry.clone()),
    };
    storage::write_json(&cache_path(cache_root, game_key), &record)?;
    Ok(entry)
}

pub fn forget_cache(cache_root: &Path, game_key: &str) {
    let _ = fs::remove_file(cache_path(cache_root, game_key));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[test]
    fn title_normalization_terms_and_matching_handle_accents_scripts_and_years() {
        assert_eq!(
            search_terms("Onimusha: Way of the Sword"),
            ["Onimusha", "Way", "of", "the", "Sword"]
        );
        assert_eq!(normalize_title("Portal 2: Co-op!"), "portal2coop");
        assert_eq!(normalize_title("Pokémon Red"), "pokemonred");
        assert_eq!(normalize_title("Witcher III"), "witcher3");
        assert_eq!(search_terms("ゼルダの伝説"), ["ゼルダの伝説"]);

        let hits = [
            SearchHit {
                game_id: 1,
                game_name: "Portal 2: Sixense Perceptual Pack".into(),
                game_type: Some("dlc".into()),
                ..Default::default()
            },
            SearchHit {
                game_id: 7231,
                game_name: "Portal 2".into(),
                game_type: Some("game".into()),
                comp_main: Some(30_885.0),
                comp_plus: Some(46_800.0),
                comp_100: Some(82_549.0),
                release_world: Some(2011),
                ..Default::default()
            },
        ];
        let (matched, kind) = pick_match("Portal 2", Some(2011), &hits).unwrap();
        assert_eq!(matched.game_id, 7231);
        assert_eq!(kind, MatchKind::Exact);

        let (close, kind) = pick_match("Portal 2: Sixense", None, &hits).unwrap();
        assert_eq!(close.game_id, 7231);
        assert_eq!(kind, MatchKind::Close);

        assert!(pick_match("Portal 2: Sixense", Some(2024), &hits).is_none());
        assert!(pick_match("Half-Life", None, &hits).is_none());
        assert!(pick_match("!!!", None, &hits).is_none());

        let remakes = [
            SearchHit {
                game_id: 10,
                game_name: "Resident Evil 4".into(),
                release_world: Some(2005),
                ..Default::default()
            },
            SearchHit {
                game_id: 20,
                game_name: "Resident Evil 4".into(),
                release_world: Some(2023),
                ..Default::default()
            },
        ];
        assert_eq!(
            pick_match("Resident Evil 4", Some(2023), &remakes)
                .unwrap()
                .0
                .game_id,
            20
        );

        let aliases = [SearchHit {
            game_id: 3,
            game_name: "Pocket Monsters Red".into(),
            game_alias: Some("Pokemon Red, Red Version".into()),
            ..Default::default()
        }];
        assert_eq!(
            pick_match("Pokémon Red", None, &aliases).unwrap().0.game_id,
            3
        );
    }

    #[test]
    fn compact_label_and_tooltip_format_durations_cleanly() {
        assert_eq!(format_hours(0.5), "30m");
        assert_eq!(format_hours(8.5), "8.5h");
        assert_eq!(format_hours(8.04), "8h");
        assert_eq!(format_hours(28.2), "28h");
        assert_eq!(format_hours(51.8), "52h");

        let entry = HltbEntry {
            game_id: 1,
            game_name: "Elden Ring".into(),
            main_story: 28.1,
            main_extra: 52.3,
            completionist: 133.4,
            all_styles: Some(60.0),
            ..Default::default()
        };
        assert_eq!(
            entry.compact_label().as_deref(),
            Some("Main 28h · Extra 52h")
        );
        let tip = entry.tooltip_text();
        assert!(tip.contains("HowLongToBeat · Elden Ring"));
        assert!(tip.contains("Main Story: 28h"));
        assert!(tip.contains("Main + Extra: 52h"));
        assert!(tip.contains("Completionist: 133h"));
        assert!(tip.contains("All Styles: 60h"));

        let main_only = HltbEntry {
            game_id: 2,
            game_name: "Short Hike".into(),
            main_story: 1.5,
            completionist: 4.5,
            ..Default::default()
        };
        assert_eq!(
            main_only.compact_label().as_deref(),
            Some("Main 1.5h · 100% 4.5h")
        );
    }

    #[test]
    fn parses_game_page_next_data_and_release_years() {
        let html = r#"<html><head></head><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"game":{"data":{"game":[{"game_id":7231,"game_name":"Portal 2","comp_main":30600,"comp_plus":46800,"comp_100":82800,"comp_all":39600,"release_world":"2011"}]}}}}}</script></body></html>"#;
        let entry = parse_game_page("https://howlongtobeat.com", html).unwrap();
        assert_eq!(entry.game_id, 7231);
        assert_eq!(entry.game_name, "Portal 2");
        assert!((entry.main_story - 8.5).abs() < 1e-6);
        assert!((entry.main_extra - 13.0).abs() < 1e-6);
        assert!((entry.completionist - 23.0).abs() < 1e-6);
        assert_eq!(entry.release_year, Some(2011));
        assert_eq!(
            entry.web_url.as_deref(),
            Some("https://howlongtobeat.com/game/7231")
        );
        assert!(parse_game_page("https://howlongtobeat.com", "<html></html>").is_none());

        assert_eq!(release_year("2022.02.25"), Some(2022));
        assert_eq!(release_year("Apr 19, 2011"), Some(2011));
        assert_eq!(release_year(""), None);
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> (String, String) {
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        while !buf.ends_with(b"\r\n\r\n") {
            if stream.read_exact(&mut byte).is_err() {
                break;
            }
            buf.push(byte[0]);
        }
        let header_str = String::from_utf8_lossy(&buf).into_owned();
        let content_len = header_str
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let mut body = vec![0u8; content_len];
        if content_len > 0 {
            let _ = stream.read_exact(&mut body);
        }
        (header_str, String::from_utf8_lossy(&body).into_owned())
    }

    #[test]
    fn http_protocol_handles_honeypot_token_refresh_disk_cache_and_overrides() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let server_requests = requests.clone();

        let server = std::thread::spawn(move || {
            let mut search_calls = 0usize;
            for stream in listener.incoming().take(5) {
                let mut stream = stream.unwrap();
                server_requests.fetch_add(1, Ordering::SeqCst);
                let (headers, body) = read_http_request(&mut stream);
                let first_line = headers.lines().next().unwrap_or("");
                let (status, content_type, resp_body) =
                    if first_line.starts_with("GET /api/search/site/init") {
                        let tok = if search_calls == 0 { "tok1" } else { "tok2" };
                        (
                            "200 OK",
                            "application/json",
                            format!(r#"{{"token":"{tok}","hpKey":"hpField","hpVal":"hpSecret"}}"#),
                        )
                    } else if first_line.starts_with("POST /api/search/site") {
                        search_calls += 1;
                        let lower = headers.to_ascii_lowercase();
                        assert!(lower.contains("x-hp-key: hpfield"));
                        assert!(lower.contains("x-hp-val: hpsecret"));
                        let payload: Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(payload["hpField"], "hpSecret");
                        if search_calls == 1 {
                            assert!(lower.contains("x-auth-token: tok1"));
                            ("403 Forbidden", "application/json", "{}".into())
                        } else {
                            assert!(lower.contains("x-auth-token: tok2"));
                            (
                                "200 OK",
                                "application/json",
                                r#"{"data":[{"game_id":7231,"game_name":"Portal 2","game_type":"game","comp_main":30600,"comp_plus":46800,"comp_100":82800,"release_world":2011}]}"#.into(),
                            )
                        }
                    } else if first_line.starts_with("GET /game/999") {
                        (
                            "200 OK",
                            "text/html",
                            r#"<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"game":{"data":{"game":[{"game_id":999,"game_name":"Portal 2 Community","comp_main":7200,"comp_plus":14400,"comp_100":28800}]}}}}}</script></html>"#.into(),
                        )
                    } else {
                        ("404 Not Found", "text/plain", String::new())
                    };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let client = HltbClient::with_base_url(&base).unwrap();

        // Cold lookup: init (tok1) -> 403 -> init (tok2) -> 200 (4 requests total).
        let entry = get_or_fetch_with_client(
            &client,
            dir.path(),
            "steam:620",
            "Portal 2",
            Some(2011),
            None,
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(entry.game_id, 7231);
        assert_eq!(entry.match_kind, MatchKind::Exact);
        assert_eq!(requests.load(Ordering::SeqCst), 4);

        // Second lookup is served straight from offline disk cache (0 new requests).
        let from_cache = cached(dir.path(), "steam:620", "Portal 2", None)
            .unwrap()
            .unwrap();
        assert_eq!(from_cache.game_id, 7231);
        let again = get_or_fetch_with_client(
            &client,
            dir.path(),
            "steam:620",
            "Portal 2",
            Some(2011),
            None,
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(again.game_id, 7231);
        assert_eq!(requests.load(Ordering::SeqCst), 4);

        // Manual override fetches /game/999 (5th request) and persists to disk cache.
        let manual = get_or_fetch_with_client(
            &client,
            dir.path(),
            "steam:620",
            "Portal 2",
            Some(2011),
            Some(&HltbOverride::Game { id: 999 }),
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(manual.game_id, 999);
        assert_eq!(manual.match_kind, MatchKind::Manual);
        assert_eq!(requests.load(Ordering::SeqCst), 5);

        // "Not on HLTB" override suppresses lookup immediately without network.
        let none = get_or_fetch_with_client(
            &client,
            dir.path(),
            "steam:620",
            "Portal 2",
            Some(2011),
            Some(&HltbOverride::None),
            false,
        )
        .unwrap();
        assert!(none.is_none());
        assert_eq!(requests.load(Ordering::SeqCst), 5);

        // save_manual_hit caches instantaneously without network.
        let saved = save_manual_hit(
            dir.path(),
            "steam:620",
            "Portal 2",
            &SearchHit {
                game_id: 555,
                game_name: "Picked Game".into(),
                comp_main: Some(36_000.0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(saved.game_id, 555);
        assert_eq!(
            cached(
                dir.path(),
                "steam:620",
                "Portal 2",
                Some(&HltbOverride::Game { id: 555 })
            )
            .unwrap()
            .unwrap()
            .game_name,
            "Picked Game"
        );

        server.join().unwrap();
    }

    #[test]
    fn network_errors_preserve_existing_cache_and_title_change_invalidates_auto_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = cache_path(dir.path(), "epic:control");
        let stale = CachedRecord {
            checked_at: 1,
            title: "Control".into(),
            override_id: None,
            entry: Some(HltbEntry {
                game_id: 57507,
                game_name: "Control".into(),
                main_story: 11.5,
                main_extra: 19.0,
                completionist: 29.0,
                match_kind: MatchKind::Exact,
                ..Default::default()
            }),
        };
        storage::write_json(&path, &stale).unwrap();

        // Unreachable port: non-forced lookup keeps the stale cached entry instead of erasing it.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = listener.local_addr().unwrap();
        drop(listener);
        let client = HltbClient::with_base_url(format!("http://{dead_addr}")).unwrap();
        let preserved = get_or_fetch_with_client(
            &client,
            dir.path(),
            "epic:control",
            "Control",
            None,
            None,
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(preserved.game_id, 57507);

        // Renaming the display title invalidates the cached auto-match.
        assert!(cached(dir.path(), "epic:control", "Control Ultimate Edition", None).is_none());
        // Fresh cache entry is returned for matching title.
        let fresh = CachedRecord {
            checked_at: util::unix_now(),
            ..stale
        };
        storage::write_json(&path, &fresh).unwrap();
        assert_eq!(
            cached(dir.path(), "epic:control", "Control", None)
                .unwrap()
                .unwrap()
                .game_id,
            57507
        );
    }
}
