use crate::model::{LibraryGame, Report};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

mod epic;
mod gog;
mod local;
mod retro;
mod steam;
pub mod trophies;
mod ubisoft;
mod xbox;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrophyGrade {
    Platinum,
    Gold,
    Silver,
    Bronze,
}

impl TrophyGrade {
    pub fn from_ttype(ttype: &str) -> Option<Self> {
        match ttype.trim().chars().next()?.to_ascii_uppercase() {
            'P' => Some(Self::Platinum),
            'G' => Some(Self::Gold),
            'S' => Some(Self::Silver),
            'B' => Some(Self::Bronze),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Platinum => "Platinum",
            Self::Gold => "Gold",
            Self::Silver => "Silver",
            Self::Bronze => "Bronze",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AchievementGroup {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dlc_app_id: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

impl AchievementGroup {
    pub fn is_dlc(&self) -> bool {
        self.dlc_app_id.is_some_and(|id| id != 0)
    }

    pub fn display_title(&self) -> &str {
        if self.name.trim().is_empty() {
            "Base Game"
        } else {
            self.name.trim()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AchievementSection<'a> {
    pub group: Option<&'a AchievementGroup>,
    pub indices: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayerStats {
    pub account: String,
    pub source: String,
    pub playtime_seconds: Option<u64>,
    #[serde(default)]
    pub last_played: Option<u64>,
    pub achievements: Vec<Achievement>,
    pub total: Option<usize>,
    pub unlocked_count: Option<usize>,
    pub partial: bool,
    pub updated: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<AchievementGroup>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Achievement {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub unlocked: bool,
    #[serde(default)]
    pub hidden: bool,
    pub unlocked_at: Option<u64>,
    /// Fraction completed; unknown progress is distinct from zero.
    pub progress: Option<f64>,
    /// Percentage of players who unlocked this achievement.
    pub rarity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<TrophyGrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hardcore: bool,
}

impl Achievement {
    pub fn description_text(&self) -> Option<&str> {
        let text = self.description.trim();
        (!text.is_empty() && !text.split_whitespace().eq(self.name.split_whitespace()))
            .then_some(text)
    }
    pub fn concealed(&self) -> bool {
        self.hidden && !self.unlocked
    }
    pub fn completion(&self) -> f64 {
        if self.unlocked {
            1.
        } else {
            self.progress
                .filter(|p| p.is_finite())
                .unwrap_or(0.)
                .clamp(0., 1.)
        }
    }
}

impl PlayerStats {
    pub fn has_data(&self) -> bool {
        self.playtime_seconds.is_some()
            || self.last_played.is_some()
            || !self.achievements.is_empty()
    }
    /// Unlocked and total achievements; a partial list relies on the store's own counts.
    pub fn progress(&self) -> (usize, usize) {
        let total = self.total.unwrap_or(self.achievements.len());
        let unlocked = self
            .unlocked_count
            .unwrap_or_else(|| self.achievements.iter().filter(|a| a.unlocked).count());
        (unlocked.min(total), total)
    }
    pub fn by_progress(&self) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.achievements.len()).collect();
        indices.sort_by(|&a, &b| {
            let (a, b) = (&self.achievements[a], &self.achievements[b]);
            b.completion()
                .total_cmp(&a.completion())
                .then_with(|| rarity_order(a, b))
                .then_with(|| a.name.cmp(&b.name))
        });
        indices
    }
    pub fn featured(&self) -> Option<usize> {
        let earned = self.achievements.iter().any(|a| a.unlocked);
        (0..self.achievements.len())
            .filter(|&i| {
                !self.achievements[i].concealed() && (!earned || self.achievements[i].unlocked)
            })
            .min_by(|&i, &j| {
                let (a, b) = (&self.achievements[i], &self.achievements[j]);
                rarity_order(a, b)
                    .then_with(|| b.unlocked_at.cmp(&a.unlocked_at))
                    .then_with(|| b.completion().total_cmp(&a.completion()))
                    .then_with(|| a.name.cmp(&b.name))
            })
    }
    pub fn highlights(&self) -> Vec<usize> {
        let mut indices = self.by_progress();
        indices.sort_by(|&a, &b| {
            let (a, b) = (&self.achievements[a], &self.achievements[b]);
            b.unlocked
                .cmp(&a.unlocked)
                .then_with(|| {
                    if a.unlocked {
                        rarity_order(a, b)
                    } else {
                        b.completion()
                            .total_cmp(&a.completion())
                            .then_with(|| rarity_order(a, b))
                    }
                })
                .then_with(|| b.unlocked_at.cmp(&a.unlocked_at))
                .then_with(|| a.name.cmp(&b.name))
        });
        indices.retain(|&i| !self.achievements[i].concealed());
        indices
    }

    pub fn sections<'a>(&'a self, ordered: &[usize]) -> Vec<AchievementSection<'a>> {
        let active_groups: Vec<&AchievementGroup> =
            self.groups.iter().filter(|g| !g.archived).collect();
        if active_groups.len() <= 1 {
            return Vec::new();
        }
        let mut sections: Vec<AchievementSection<'a>> = active_groups
            .into_iter()
            .map(|group| {
                let indices: Vec<usize> = ordered
                    .iter()
                    .copied()
                    .filter(|&i| {
                        self.achievements
                            .get(i)
                            .and_then(|a| a.group.as_deref())
                            == Some(group.id.as_str())
                    })
                    .collect();
                AchievementSection {
                    group: Some(group),
                    indices,
                }
            })
            .filter(|s| !s.indices.is_empty())
            .collect();
        let assigned: std::collections::HashSet<usize> = sections
            .iter()
            .flat_map(|s| s.indices.iter().copied())
            .collect();
        let remaining: Vec<usize> = ordered
            .iter()
            .copied()
            .filter(|i| !assigned.contains(i))
            .collect();
        if !remaining.is_empty() {
            sections.push(AchievementSection {
                group: None,
                indices: remaining,
            });
        }
        if sections.len() <= 1 {
            Vec::new()
        } else {
            sections
        }
    }
}
fn rarity_order(a: &Achievement, b: &Achievement) -> Ordering {
    a.rarity
        .unwrap_or(f64::INFINITY)
        .total_cmp(&b.rarity.unwrap_or(f64::INFINITY))
}

fn cache_path(game: &LibraryGame, account: &str, root: &Path) -> PathBuf {
    cache_path_version(
        game,
        account,
        root,
        if game.store == "steam" { 3 } else { 1 },
    )
}
fn cache_path_version(game: &LibraryGame, account: &str, root: &Path, version: i32) -> PathBuf {
    let mut hash = DefaultHasher::new();
    (version, &game.key, account).hash(&mut hash);
    root.join(format!("{:016x}.json", hash.finish()))
}
fn json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&read(path, 8 * 1024 * 1024)?).ok()
}
fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    crate::util::read_limited(fs::File::open(path).ok()?, limit).ok()?
}
fn client() -> Option<&'static reqwest::blocking::Client> {
    static CLIENT: crate::http::Shared = std::sync::LazyLock::new(|| {
        crate::http::build(
            reqwest::blocking::Client::builder(),
            Duration::from_secs(10),
        )
    });
    crate::http::shared(&CLIENT).ok()
}
fn response(response: reqwest::blocking::Response) -> Option<serde_json::Value> {
    let data =
        crate::util::read_limited(response.error_for_status().ok()?, 8 * 1024 * 1024).ok()??;
    serde_json::from_slice(&data).ok()
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorePlaytimeSnapshot {
    pub game_key: String,
    pub title: String,
    pub playtime_seconds: u64,
    pub last_played: Option<u64>,
}

pub fn yearly_achievements_summary(cache_root: &Path, year: i32) -> (u32, u32) {
    use chrono::Datelike;
    let Ok(entries) = fs::read_dir(cache_root) else {
        return (0, 0);
    };
    let mut total = 0u32;
    let mut rare = 0u32;
    for entry in entries.flatten() {
        let Some(bytes) = read(&entry.path(), 2 * 1024 * 1024) else {
            continue;
        };
        let Ok(saved) = serde_json::from_slice::<PlayerStats>(&bytes) else {
            continue;
        };
        for ach in &saved.achievements {
            if !ach.unlocked {
                continue;
            }
            let Some(ts) = ach.unlocked_at.filter(|&t| t > 0) else {
                continue;
            };
            let date = crate::game_sessions::date_from_unix(ts);
            if date.year() == year {
                total = total.saturating_add(1);
                if ach.rarity.is_some_and(|r| r < 10.) {
                    rare = rare.saturating_add(1);
                }
            }
        }
    }
    (total, rare)
}

pub fn refresh_xbox_play_history(cache_root: &Path, force: bool) -> usize {
    xbox::refresh_play_history(cache_root, force).len()
}

pub fn library_playtime_snapshots(
    report: &Report,
    cache_root: &Path,
) -> Vec<StorePlaytimeSnapshot> {
    use std::collections::HashMap;

    let mut heroic_map: HashMap<String, (u64, Option<u64>)> = HashMap::new();
    let mut lutris_map: HashMap<(String, String), (u64, Option<u64>)> = HashMap::new();

    for home in crate::discovery::homes(report) {
        for suffix in [
            ".config/heroic",
            ".var/app/com.heroicgameslauncher.hgl/config/heroic",
            "AppData/Roaming/heroic",
        ] {
            if let Some(obj) = json(&home.path.join(suffix).join("store/timestamp.json"))
                .and_then(|v| v.as_object().cloned())
            {
                for (id, entry) in obj {
                    let secs = entry["totalPlayed"]
                        .as_f64()
                        .filter(|n| n.is_finite() && *n > 0.)
                        .map(|m| (m * 60.) as u64)
                        .unwrap_or(0);
                    let last = entry["lastPlayed"]
                        .as_str()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.timestamp().max(0) as u64);
                    let slot = heroic_map.entry(id).or_insert((0, None));
                    slot.0 = slot.0.max(secs);
                    slot.1 = slot.1.max(last);
                }
            }
        }
        for suffix in [
            ".local/share/lutris/pga.db",
            ".var/app/net.lutris.Lutris/data/lutris/pga.db",
        ] {
            let path = home.path.join(suffix);
            if !path.is_file() {
                continue;
            }
            if let Ok(db) = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) && let Ok(mut stmt) = db.prepare(
                "SELECT service, service_id, MAX(playtime), MAX(lastplayed) FROM games WHERE service IS NOT NULL AND service_id IS NOT NULL GROUP BY service, service_id",
            ) && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<f64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (service, service_id, hours, last) = row;
                    let secs = hours
                        .filter(|h| h.is_finite() && *h > 0.)
                        .map(|h| (h * 3600.) as u64)
                        .unwrap_or(0);
                    let last_u64 = last.filter(|&t| t > 0).map(|t| t as u64);
                    if secs > 0 || last_u64.is_some() {
                        let slot = lutris_map.entry((service, service_id)).or_insert((0, None));
                        slot.0 = slot.0.max(secs);
                        slot.1 = slot.1.max(last_u64);
                    }
                }
            }
        }
    }

    let mut cached_by_key: HashMap<String, (u64, Option<u64>)> = HashMap::new();
    if let Ok(entries) = fs::read_dir(cache_root) {
        let mut by_account_key: HashMap<String, String> = HashMap::new();
        for game in &report.catalog {
            let account = match game.store.as_str() {
                "steam" => steam::cached(game, report).account,
                "epic" | "epic_v2" => epic::cached(game, report).account,
                "ubisoft" => ubisoft::cached(game, report, cache_root).account,
                "xbox" => xbox::cached(game).account,
                _ => String::new(),
            };
            if !account.is_empty() {
                let p = cache_path(game, &account, cache_root);
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    by_account_key.insert(name.to_owned(), game.key.clone());
                }
            }
        }
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(game_key) = by_account_key.get(&name) else {
                continue;
            };
            if let Some(bytes) = read(&entry.path(), 2 * 1024 * 1024)
                && let Ok(saved) = serde_json::from_slice::<PlayerStats>(&bytes)
            {
                let secs = saved.playtime_seconds.unwrap_or(0);
                let latest_ach = saved
                    .achievements
                    .iter()
                    .filter(|a| a.unlocked)
                    .filter_map(|a| a.unlocked_at)
                    .max();
                let last = saved.last_played.max(latest_ach);
                if secs > 0 || last.is_some() {
                    let slot = cached_by_key.entry(game_key.clone()).or_insert((0, None));
                    slot.0 = slot.0.max(secs);
                    slot.1 = slot.1.max(last);
                }
            }
        }
    }

    let shortcut_map = crate::steam::userdata::shortcut_playtimes(report);
    let xbox_history = xbox::cached_play_history(cache_root);
    let mut out = Vec::new();
    for game in &report.catalog {
        let mut secs = 0u64;
        let mut last = None;

        if let Some(hist) = &game.steam_play_history {
            if let Some(m) = hist.minutes_played {
                secs = secs.max(m.saturating_mul(60));
            }
            last = last.max(hist.last_played.filter(|&t| t > 0));
        }

        if game.store == "xbox"
            && let Some(entry) = xbox::match_play_history(game, &xbox_history)
        {
            secs = secs.max(entry.minutes_played.saturating_mul(60));
            last = last.max(entry.last_played);
        }

        if let Some(shortcut_id) = crate::steam::userdata::steam_shortcut_appid(game)
            && let Some(sc) = shortcut_map.get(&shortcut_id)
        {
            secs = secs.max(sc.playtime_seconds);
            last = last.max(sc.last_played);
        }

        if matches!(game.store.as_str(), "epic" | "epic_v2")
            && let Some(&(h_secs, h_last)) = heroic_map.get(&game.id)
        {
            secs = secs.max(h_secs);
            last = last.max(h_last);
        }

        let lutris_services: &[&str] = match game.store.as_str() {
            "steam" => &["steam"],
            "epic" | "epic_v2" => &["epic"],
            "ubisoft" => &["uplay", "ubisoft"],
            "ea" => &["origin", "ea_app"],
            _ => &[],
        };
        for &svc in lutris_services {
            if let Some(&(l_secs, l_last)) = lutris_map.get(&(svc.to_owned(), game.id.clone())) {
                secs = secs.max(l_secs);
                last = last.max(l_last);
            }
        }

        if let Some(&(c_secs, c_last)) = cached_by_key.get(&game.key) {
            secs = secs.max(c_secs);
            last = last.max(c_last);
        }

        if secs > 0 || last.is_some() {
            out.push(StorePlaytimeSnapshot {
                game_key: game.key.clone(),
                title: game.title.clone(),
                playtime_seconds: secs,
                last_played: last,
            });
        }
    }
    out
}

pub fn recent_shortcut_sessions(
    report: &Report,
    now: u64,
) -> Vec<crate::game_sessions::PlaySession> {
    let shortcut_map = crate::steam::userdata::shortcut_playtimes(report);
    if shortcut_map.is_empty() {
        return Vec::new();
    }
    let window_start = now.saturating_sub(30 * 86_400);
    let mut out = Vec::new();
    for game in &report.catalog {
        let Some(shortcut_id) = crate::steam::userdata::steam_shortcut_appid(game) else {
            continue;
        };
        let Some(sc) = shortcut_map.get(&shortcut_id) else {
            continue;
        };
        if sc.recent_2wks_seconds == 0 {
            continue;
        }
        let anchor = sc
            .last_played
            .filter(|&t| t >= window_start && t <= now)
            .unwrap_or(now);
        out.push(crate::game_sessions::PlaySession {
            id: format!("shortcut:{shortcut_id}"),
            game_key: game.key.clone(),
            title: game.title.clone(),
            started_at: anchor,
            ended_at: anchor,
            duration_seconds: sc.recent_2wks_seconds,
            imported: true,
        });
    }
    out
}

pub fn cached(game: &LibraryGame, report: &Report, root: &Path) -> PlayerStats {
    cached_with_data(game, report, root, None)
}

pub fn cached_with_data(
    game: &LibraryGame,
    report: &Report,
    root: &Path,
    data_dir: Option<&Path>,
) -> PlayerStats {
    let mut stats = match game.store.as_str() {
        "steam" => steam::cached(game, report),
        "epic" | "epic_v2" => epic::cached(game, report),
        "gog" => data_dir
            .map(|d| gog::cached(game, d))
            .unwrap_or_default(),
        "ubisoft" => ubisoft::cached(game, report, root),
        "ea" => local::ea(game, report),
        "xbox" => {
            let mut stats = xbox::cached(game);
            let history = xbox::cached_play_history(root);
            if let Some(entry) = xbox::match_play_history(game, &history) {
                if entry.minutes_played > 0 {
                    stats.playtime_seconds = Some(entry.minutes_played.saturating_mul(60));
                }
                stats.last_played = entry.last_played;
            }
            stats
        }
        _ => trophies::load_for_game(game, root).unwrap_or_default(),
    };
    if stats.achievements.is_empty()
        && let Some(trophy_stats) = trophies::load_for_game(game, root)
    {
        stats = trophy_stats;
    }
    if stats.account.is_empty()
        && let Some(data_dir) = data_dir
        && retro::is_candidate(game)
        && let Some(ra) = crate::retroachievements::load_account(data_dir)
    {
        stats.account = ra.username;
        stats.source = "RetroAchievements".into();
    }
    if stats.playtime_seconds.is_none() {
        stats.playtime_seconds = local::playtime(game, report);
    }
    if game.store != "steam"
        && let Some(shortcut_id) = crate::steam::userdata::steam_shortcut_appid(game)
        && let Some(sc) = crate::steam::userdata::shortcut_playtimes(report).get(&shortcut_id)
    {
        if sc.playtime_seconds > 0 {
            stats.playtime_seconds = Some(
                stats
                    .playtime_seconds
                    .unwrap_or(0)
                    .max(sc.playtime_seconds),
            );
        }
        if let Some(last) = sc.last_played {
            stats.last_played = Some(stats.last_played.unwrap_or(0).max(last));
        }
    }
    if stats.account.is_empty() {
        return stats;
    }
    let stored = read(&cache_path(game, &stats.account, root), 8 * 1024 * 1024)
        .map(|b| (b, false))
        .or_else(|| {
            if game.store != "steam" {
                return None;
            }
            read(
                &cache_path_version(game, &stats.account, root, 2),
                8 * 1024 * 1024,
            )
            .or_else(|| {
                read(
                    &cache_path_version(game, &stats.account, root, 1),
                    8 * 1024 * 1024,
                )
            })
            .map(|b| (b, true))
        });
    if !stats.account.is_empty()
        && let Some((data, legacy)) = stored
        && let Ok(mut saved) = serde_json::from_slice::<PlayerStats>(&data)
        && saved.account == stats.account
    {
        for local in &mut stats.achievements {
            if let Some(a) = saved.achievements.iter_mut().find(|a| {
                if game.store == "steam" {
                    a.id.eq_ignore_ascii_case(&local.id)
                } else {
                    a.id == local.id
                }
            }) {
                local.rarity = local.rarity.or(a.rarity);
                local.group = local.group.clone().or_else(|| a.group.clone());
                a.hidden |= local.hidden;
                local.hidden |= a.hidden;
                if local.unlocked {
                    a.unlocked = true;
                    a.unlocked_at = local.unlocked_at.or(a.unlocked_at);
                }
                if local.progress.is_some() {
                    a.progress = local.progress;
                }
            }
        }
        if !saved.achievements.is_empty() && (stats.partial || stats.achievements.is_empty()) {
            stats.achievements = saved.achievements;
            stats.total = saved.total;
            stats.unlocked_count = Some(
                saved
                    .unlocked_count
                    .unwrap_or(0)
                    .max(stats.achievements.iter().filter(|a| a.unlocked).count()),
            );
            stats.partial = saved.partial;
            if stats.groups.is_empty() {
                stats.groups = saved.groups;
            }
        } else if stats.groups.is_empty() && !saved.groups.is_empty() {
            stats.groups = saved.groups;
        }
        stats.playtime_seconds = stats.playtime_seconds.or(saved.playtime_seconds);
        stats.last_played = stats.last_played.max(saved.last_played);
        stats.updated = if legacy { 0 } else { saved.updated };
    }
    if game.store == "steam" {
        steam::apply_local_schema(game, report, &mut stats);
    }
    stats
}

pub fn refresh(game: &LibraryGame, report: &Report, root: &Path) -> PlayerStats {
    refresh_with_data(game, report, root, None)
}

pub fn refresh_with_data(
    game: &LibraryGame,
    report: &Report,
    root: &Path,
    data_dir: Option<&Path>,
) -> PlayerStats {
    let mut stats = cached_with_data(game, report, root, data_dir);
    if crate::http::network_disabled()
        || (stats.updated > 0 && crate::util::unix_now().saturating_sub(stats.updated) < 900)
    {
        return stats;
    }
    let refreshed = match game.store.as_str() {
        "steam" => steam::refresh(game, &mut stats),
        "epic" | "epic_v2" => epic::refresh(game, report, &mut stats),
        "gog" => data_dir.is_some_and(|d| gog::refresh(game, d, &mut stats)),
        "xbox" => xbox::refresh(game, &mut stats, root),
        _ => data_dir.is_some_and(|d| retro::refresh(game, d, root, &mut stats)),
    };
    if refreshed && !stats.account.is_empty() {
        stats.updated = crate::util::unix_now();
        if fs::create_dir_all(root).is_ok()
            && let Ok(mut file) = tempfile::NamedTempFile::new_in(root)
            && serde_json::to_writer(&mut file, &stats).is_ok()
        {
            let _ = file.persist(cache_path(game, &stats.account, root));
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_prefers_store_counts_over_a_partial_list() {
        let listed = PlayerStats {
            achievements: vec![
                Achievement {
                    unlocked: true,
                    ..Default::default()
                },
                Achievement::default(),
            ],
            ..Default::default()
        };
        assert_eq!(listed.progress(), (1, 2));
        let partial = PlayerStats {
            total: Some(50),
            unlocked_count: Some(12),
            partial: true,
            ..listed
        };
        assert_eq!(partial.progress(), (12, 50));
    }
    #[test]
    fn secret_locked_achievements_do_not_leak_into_previews() {
        let stats = PlayerStats {
            achievements: vec![
                Achievement {
                    name: "Secret".into(),
                    hidden: true,
                    ..Default::default()
                },
                Achievement {
                    name: "Earned secret".into(),
                    hidden: true,
                    unlocked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(stats.featured(), Some(1));
        assert_eq!(stats.highlights(), vec![1]);
        assert_eq!(stats.by_progress().len(), 2);
        let legacy: Achievement = serde_json::from_value(serde_json::json!({
            "id":"a","name":"A","description":"","icon":"","unlocked":false,
            "unlocked_at":null,"progress":null,"rarity":null
        }))
        .unwrap();
        assert!(!legacy.hidden);
    }
    #[test]
    fn featured_uses_rarest_earned_achievement_or_latest_unlock_without_rarity() {
        let mut s = PlayerStats {
            achievements: vec![
                Achievement {
                    unlocked: true,
                    unlocked_at: Some(100),
                    ..Default::default()
                },
                Achievement {
                    unlocked: true,
                    unlocked_at: Some(200),
                    ..Default::default()
                },
                Achievement {
                    rarity: Some(0.1),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(s.featured(), Some(1));
        s.achievements[0].rarity = Some(1.);
        s.achievements[1].rarity = Some(20.);
        assert_eq!(s.featured(), Some(0));
        s.achievements[0].unlocked = false;
        s.achievements[1].unlocked = false;
        assert_eq!(s.featured(), Some(2));
    }
    #[test]
    fn repeated_achievement_names_are_not_rendered_as_descriptions() {
        let mut a = Achievement {
            name: "Reached Coal Pits".into(),
            description: " Reached  Coal\nPits ".into(),
            ..Default::default()
        };
        assert_eq!(a.description_text(), None);
        a.description = " Find the entrance to the mines ".into();
        assert_eq!(a.description_text(), Some("Find the entrance to the mines"));
    }
    #[test]
    fn rarity_previews_and_progress_order_are_independent() {
        assert_eq!(number(&serde_json::json!("12.5")), Some(12.5));
        assert_eq!(number(&serde_json::json!("NaN")), None);
        let stats = PlayerStats {
            achievements: vec![
                Achievement {
                    name: "common".into(),
                    unlocked: true,
                    rarity: Some(90.),
                    ..Default::default()
                },
                Achievement {
                    name: "rare".into(),
                    unlocked: true,
                    rarity: Some(1.2),
                    ..Default::default()
                },
                Achievement {
                    name: "almost".into(),
                    progress: Some(0.9),
                    rarity: Some(0.1),
                    ..Default::default()
                },
                Achievement {
                    name: "started".into(),
                    progress: Some(0.1),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(stats.highlights(), vec![1, 0, 2, 3]);
        assert_eq!(stats.by_progress(), vec![1, 0, 2, 3]);
        assert_ne!(
            cache_path(
                &crate::catalog::entry("steam", "1", "", vec![], ""),
                "a",
                Path::new("/")
            ),
            cache_path(
                &crate::catalog::entry("steam", "1", "", vec![], ""),
                "b",
                Path::new("/")
            )
        );
        assert!(!PlayerStats::default().has_data());
        assert!(
            PlayerStats {
                playtime_seconds: Some(0),
                ..Default::default()
            }
            .has_data()
        );
    }
}
