use crate::{
    player_stats::{Achievement, PlayerStats},
    retroachievements::RetroAccount,
    storage, util,
};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const BASE: &str = "https://retroachievements.org/API/";
pub const MEDIA: &str = "https://media.retroachievements.org";
const USER_AGENT: &str = concat!("Raesir/", env!("CARGO_PKG_VERSION"));
const CORE_FLAG: u64 = 3;
const LIST_MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub username: String,
    pub token: String,
    pub points: u32,
    pub softcore_points: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub username: String,
    pub hardcore_points: u32,
    pub softcore_points: u32,
    pub true_points: u32,
    pub avatar_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedGame {
    pub id: u32,
    pub title: String,
    #[serde(default)]
    pub achievements: u32,
    #[serde(default)]
    pub hashes: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct CachedGameList {
    fetched_at: u64,
    games: Vec<ListedGame>,
}

pub fn dorequest_url(base: &str) -> String {
    let host = base.strip_suffix("API/").unwrap_or(base);
    format!("{}/dorequest.php", host.trim_end_matches('/'))
}

fn form_encode(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", crate::catalog::encode(k), crate::catalog::encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn scrub(text: String, secrets: &[&str]) -> String {
    secrets
        .iter()
        .filter(|s| !s.is_empty())
        .fold(text, |acc, s| acc.replace(s, "***"))
}

fn client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    crate::http::build(reqwest::blocking::Client::builder(), timeout)
}

fn post_dorequest(
    base: &str,
    params: &[(&str, &str)],
    secrets: &[&str],
    big: bool,
) -> Result<Value, String> {
    let http = client(Duration::from_secs(if big { 120 } else { 30 }))?;
    let resp = http
        .post(dorequest_url(base))
        .header("User-Agent", USER_AGENT)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_encode(params))
        .send()
        .map_err(|e| scrub(format!("RetroAchievements request failed: {e}"), secrets))?;
    let status = resp.status().as_u16();
    let limit = if big {
        128 * 1024 * 1024
    } else {
        16 * 1024 * 1024
    };
    let bytes = util::read_limited(resp, limit)
        .map_err(|e| scrub(e.to_string(), secrets))?
        .ok_or("RetroAchievements response exceeded size limit")?;
    let doc: Option<Value> = serde_json::from_slice(&bytes).ok();
    let error = doc
        .as_ref()
        .and_then(|d| d.get("Error"))
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty())
        .map(str::to_owned);
    match status {
        401 | 403 => {
            return Err(scrub(
                error.unwrap_or_else(|| "RetroAchievements rejected the credentials".into()),
                secrets,
            ));
        }
        429 => return Err("RetroAchievements rate limit reached (HTTP 429)".into()),
        s if !(200..300).contains(&s) => return Err(format!("RetroAchievements returned HTTP {s}")),
        _ => {}
    }
    let doc = doc.ok_or("RetroAchievements returned invalid JSON")?;
    if doc.get("Success").and_then(Value::as_bool) == Some(false) {
        return Err(scrub(
            error.unwrap_or_else(|| "RetroAchievements refused the request".into()),
            secrets,
        ));
    }
    Ok(doc)
}

fn get_web_api(
    base: &str,
    api_key: &str,
    endpoint: &str,
    params: &[(&str, &str)],
) -> Result<Value, String> {
    let http = client(Duration::from_secs(30))?;
    let mut query = vec![("y", api_key)];
    query.extend_from_slice(params);
    let url = format!("{base}{endpoint}?{}", form_encode(&query));
    let resp = http
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .send()
        .map_err(|e| scrub(format!("RetroAchievements request failed: {e}"), &[api_key]))?;
    let status = resp.status().as_u16();
    match status {
        401 | 403 => return Err("RetroAchievements rejected the username or Web API key".into()),
        404 => return Err("RetroAchievements game or user not found".into()),
        429 => return Err("RetroAchievements rate limit reached (HTTP 429)".into()),
        s if !(200..300).contains(&s) => return Err(format!("RetroAchievements returned HTTP {s}")),
        _ => {}
    }
    let bytes = util::read_limited(resp, 16 * 1024 * 1024)
        .map_err(|e| scrub(e.to_string(), &[api_key]))?
        .ok_or("RetroAchievements response exceeded size limit")?;
    serde_json::from_slice(&bytes).map_err(|_| "RetroAchievements returned invalid JSON".into())
}

pub fn parse_login(doc: &Value) -> Option<Session> {
    let text = |k: &str| {
        doc.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let num = |k: &str| {
        doc.get(k)
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32
    };
    Some(Session {
        username: text("User")?,
        token: text("Token")?,
        points: num("Score"),
        softcore_points: num("SoftcoreScore"),
    })
}

pub fn login_with_password(base: &str, username: &str, password: &str) -> Result<Session, String> {
    let doc = post_dorequest(
        base,
        &[("r", "login2"), ("u", username.trim()), ("p", password)],
        &[password],
        false,
    )?;
    parse_login(&doc).ok_or_else(|| "RetroAchievements returned an unexpected login response".into())
}

pub fn validate_token(base: &str, username: &str, token: &str) -> Result<Session, String> {
    let doc = post_dorequest(
        base,
        &[("r", "login2"), ("u", username.trim()), ("t", token)],
        &[token],
        false,
    )?;
    parse_login(&doc).ok_or_else(|| "RetroAchievements returned an unexpected login response".into())
}

pub fn parse_profile(doc: &Value) -> Option<Profile> {
    let username = doc
        .get("User")?
        .as_str()
        .filter(|u| !u.is_empty())?
        .to_owned();
    let num = |k: &str| {
        doc.get(k)
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32
    };
    let pic = doc
        .get("UserPic")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Some(Profile {
        username,
        hardcore_points: num("TotalPoints"),
        softcore_points: num("TotalSoftcorePoints"),
        true_points: num("TotalTruePoints"),
        avatar_url: if pic.is_empty() {
            String::new()
        } else {
            format!("{MEDIA}{pic}")
        },
    })
}

pub fn validate_web_api_key(base: &str, username: &str, api_key: &str) -> Result<Profile, String> {
    let doc = get_web_api(
        base,
        api_key.trim(),
        "API_GetUserProfile.php",
        &[("u", username.trim())],
    )?;
    parse_profile(&doc)
        .ok_or_else(|| format!("RetroAchievements does not know the user {}", username.trim()))
}

pub fn parse_system_games(doc: &Value) -> Option<Vec<ListedGame>> {
    let items = doc.get("Response")?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(|g| {
                let achievements = g.get("NumAchievements").and_then(Value::as_u64).unwrap_or(0) as u32;
                Some(ListedGame {
                    id: u32::try_from(g.get("ID")?.as_u64()?).ok()?,
                    title: g.get("Title")?.as_str()?.to_owned(),
                    achievements,
                    hashes: g
                        .get("SupportedHashes")
                        .and_then(Value::as_array)
                        .map(|h| {
                            h.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_ascii_lowercase)
                                .collect()
                        })
                        .unwrap_or_default(),
                })
            })
            .filter(|g| g.achievements > 0)
            .collect(),
    )
}

fn list_cache_path(cache_dir: &Path, console: u32) -> PathBuf {
    cache_dir.join(format!("games_{console}.json"))
}

pub fn system_games_cached(
    cache_dir: &Path,
    base: &str,
    console: u32,
) -> Result<Vec<ListedGame>, String> {
    let path = list_cache_path(cache_dir, console);
    let cached: Option<CachedGameList> = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let now = util::unix_now();
    if let Some(ref c) = cached
        && now.saturating_sub(c.fetched_at) < LIST_MAX_AGE_SECS
    {
        return Ok(c.games.clone());
    }
    if crate::http::network_disabled() {
        return cached
            .map(|c| c.games)
            .ok_or_else(|| "Network access is disabled".to_owned());
    }
    let console_str = console.to_string();
    let fetched = post_dorequest(base, &[("r", "systemgames"), ("s", &console_str)], &[], true)
        .and_then(|doc| {
            parse_system_games(&doc)
                .ok_or_else(|| "RetroAchievements returned an unexpected system game list".into())
        });
    match (fetched, cached) {
        (Ok(games), _) => {
            let _ = storage::write_json(
                &path,
                &CachedGameList {
                    fetched_at: now,
                    games: games.clone(),
                },
            );
            Ok(games)
        }
        (Err(_), Some(stale)) => Ok(stale.games),
        (Err(e), None) => Err(e),
    }
}

pub fn parse_patch(doc: &Value) -> Option<Vec<Achievement>> {
    let data = doc.get("PatchData")?;
    let text = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Some(
        data.get("Achievements")?
            .as_array()?
            .iter()
            .filter(|a| a.get("Flags").and_then(Value::as_u64).unwrap_or(CORE_FLAG) == CORE_FLAG)
            .filter_map(|a| {
                let id = a.get("ID")?.as_u64()?;
                let badge = text(a, "BadgeName");
                let icon = Some(text(a, "BadgeURL"))
                    .filter(|u| !u.is_empty())
                    .unwrap_or_else(|| format!("{MEDIA}/Badge/{badge}.png"));
                Some(Achievement {
                    id: id.to_string(),
                    name: text(a, "Title"),
                    description: text(a, "Description"),
                    icon,
                    unlocked: false,
                    hidden: false,
                    unlocked_at: None,
                    progress: None,
                    rarity: a
                        .get("Rarity")
                        .and_then(Value::as_f64)
                        .filter(|r| r.is_finite())
                        .map(|r| r.clamp(0., 100.)),
                    points: a.get("Points").and_then(Value::as_u64).map(|p| p as u32),
                    ..Default::default()
                })
            })
            .collect(),
    )
}

pub fn parse_unlocks(doc: &Value) -> Vec<String> {
    doc.get("UserUnlocks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .map(|id| id.to_string())
        .collect()
}

fn parse_ra_timestamp(text: &str) -> Option<u64> {
    let dt = NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S")
        .ok()?
        .and_utc();
    u64::try_from(dt.timestamp()).ok().filter(|&t| t > 0)
}

pub fn parse_web_progress(doc: &Value, account: &str) -> Option<PlayerStats> {
    let players = ["NumDistinctPlayers", "NumDistinctPlayersCasual"]
        .iter()
        .find_map(|k| doc.get(*k).and_then(Value::as_f64))
        .unwrap_or(0.);
    let mut rows: Vec<(i64, u64, Achievement)> = match doc.get("Achievements")? {
        Value::Object(map) => map
            .values()
            .filter_map(|a| {
                let id = a.get("ID")?.as_u64()?;
                let date = |k: &str| a.get(k).and_then(Value::as_str).filter(|d| !d.is_empty());
                let earned = date("DateEarned");
                let earned_hc = date("DateEarnedHardcore");
                let badge = a
                    .get("BadgeName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let unlocked = earned.is_some() || earned_hc.is_some();
                let awarded = a.get("NumAwarded").and_then(Value::as_f64).unwrap_or(0.);
                let unlocked_at = earned
                    .into_iter()
                    .chain(earned_hc)
                    .filter_map(parse_ra_timestamp)
                    .min();
                let icon = if unlocked {
                    format!("{MEDIA}/Badge/{badge}.png")
                } else {
                    format!("{MEDIA}/Badge/{badge}_lock.png")
                };
                Some((
                    a.get("DisplayOrder").and_then(Value::as_i64).unwrap_or(0),
                    id,
                    Achievement {
                        id: id.to_string(),
                        name: a
                            .get("Title")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        description: a
                            .get("Description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        icon,
                        unlocked,
                        hidden: false,
                        unlocked_at,
                        progress: None,
                        rarity: (players > 0.).then(|| (awarded / players * 100.).clamp(0., 100.)),
                        points: a.get("Points").and_then(Value::as_u64).map(|p| p as u32),
                        hardcore: earned_hc.is_some(),
                        ..Default::default()
                    },
                ))
            })
            .collect(),
        _ => Vec::new(),
    };
    rows.sort_by_key(|(order, id, _)| (*order, *id));
    let achievements: Vec<Achievement> = rows.into_iter().map(|(_, _, a)| a).collect();
    let unlocked_count = achievements.iter().filter(|a| a.unlocked).count();
    Some(PlayerStats {
        account: account.to_owned(),
        source: "RetroAchievements".into(),
        playtime_seconds: None,
        last_played: None,
        total: Some(achievements.len()),
        unlocked_count: Some(unlocked_count),
        achievements,
        partial: false,
        updated: util::unix_now(),
        groups: Vec::new(),
    })
}

pub fn fetch_game_progress(
    base: &str,
    account: &RetroAccount,
    game_id: u32,
) -> Result<PlayerStats, String> {
    let g = game_id.to_string();
    if !account.api_key.trim().is_empty() {
        let doc = get_web_api(
            base,
            &account.api_key,
            "API_GetGameInfoAndUserProgress.php",
            &[("g", &g), ("u", &account.username), ("a", "1")],
        )?;
        return parse_web_progress(&doc, &account.username)
            .ok_or_else(|| "RetroAchievements returned unexpected progress data".into());
    }
    let patch = post_dorequest(
        base,
        &[
            ("r", "patch"),
            ("u", &account.username),
            ("t", &account.token),
            ("g", &g),
        ],
        &[&account.token],
        false,
    )?;
    let mut achievements =
        parse_patch(&patch).ok_or("RetroAchievements returned unexpected patch data")?;
    let softcore = parse_unlocks(&post_dorequest(
        base,
        &[
            ("r", "unlocks"),
            ("u", &account.username),
            ("t", &account.token),
            ("g", &g),
            ("h", "0"),
        ],
        &[&account.token],
        false,
    )?);
    let hardcore = parse_unlocks(&post_dorequest(
        base,
        &[
            ("r", "unlocks"),
            ("u", &account.username),
            ("t", &account.token),
            ("g", &g),
            ("h", "1"),
        ],
        &[&account.token],
        false,
    )?);
    for a in &mut achievements {
        a.hardcore = hardcore.contains(&a.id);
        a.unlocked = a.hardcore || softcore.contains(&a.id);
    }
    let unlocked_count = achievements.iter().filter(|a| a.unlocked).count();
    Ok(PlayerStats {
        account: account.username.clone(),
        source: "RetroAchievements".into(),
        playtime_seconds: None,
        last_played: None,
        total: Some(achievements.len()),
        unlocked_count: Some(unlocked_count),
        achievements,
        partial: false,
        updated: util::unix_now(),
        groups: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_login_profile_system_games_patch_and_web_progress() {
        let login = parse_login(&json!({
            "Success": true,
            "User": "Rafa",
            "Token": "tok123",
            "Score": 980,
            "SoftcoreScore": 260
        }))
        .unwrap();
        assert_eq!(login.username, "Rafa");
        assert_eq!(login.token, "tok123");
        assert_eq!(login.points, 980);

        let profile = parse_profile(&json!({
            "User": "Rafa",
            "UserPic": "/UserPic/Rafa.png",
            "TotalPoints": 1000,
            "TotalSoftcorePoints": 20,
            "TotalTruePoints": 2500
        }))
        .unwrap();
        assert_eq!(profile.avatar_url, "https://media.retroachievements.org/UserPic/Rafa.png");

        let games = parse_system_games(&json!({
            "Success": true,
            "Response": [
                {"ID": 1, "Title": "Sonic", "NumAchievements": 30, "SupportedHashes": ["ABCDEF"]},
                {"ID": 2, "Title": "NoCheevos", "NumAchievements": 0, "SupportedHashes": ["1234"]}
            ]
        }))
        .unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].hashes, ["abcdef"]);

        let patch = parse_patch(&json!({
            "Success": true,
            "PatchData": {
                "ID": 6,
                "Achievements": [
                    {"ID": 11, "Title": "First", "Description": "Go", "Flags": 3, "Points": 5, "BadgeName": "7", "Rarity": 42.5},
                    {"ID": 12, "Title": "Unofficial", "Flags": 5, "Points": 1, "BadgeName": "8"}
                ]
            }
        }))
        .unwrap();
        assert_eq!(patch.len(), 1);
        assert_eq!(patch[0].id, "11");
        assert_eq!(patch[0].points, Some(5));
        assert_eq!(patch[0].rarity, Some(42.5));

        let web = parse_web_progress(
            &json!({
                "ID": 1,
                "NumDistinctPlayers": 200,
                "Achievements": {
                    "10": {"ID": 10, "NumAwarded": 50, "Title": "Second", "Description": "Do", "Points": 5, "BadgeName": "250", "DisplayOrder": 2},
                    "9": {"ID": 9, "NumAwarded": 150, "Title": "First", "Description": "Start", "Points": 3, "BadgeName": "249", "DisplayOrder": 1,
                          "DateEarned": "2016-03-12 17:47:29", "DateEarnedHardcore": "2016-03-12 17:47:29"}
                }
            }),
            "Rafa",
        )
        .unwrap();
        assert_eq!(web.total, Some(2));
        assert_eq!(web.unlocked_count, Some(1));
        assert_eq!(web.achievements[0].id, "9");
        assert!(web.achievements[0].hardcore);
        assert!(web.achievements[0].unlocked_at.is_some());
        assert_eq!(web.achievements[0].rarity, Some(75.0));
        assert!(!web.achievements[1].unlocked);
        assert_eq!(web.achievements[1].rarity, Some(25.0));
    }

    #[test]
    fn scrubs_secrets_from_error_strings() {
        assert_eq!(
            scrub("failed with p=myPass and t=tok99".into(), &["myPass", "tok99"]),
            "failed with p=*** and t=***"
        );
    }
}
