use crate::{catalog, game_sessions, http, model::Report, steam::userdata, storage, util};
use chrono::{Datelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const FIRST_STEAM_REPLAY_YEAR: i32 = 2022;
const CURRENT_YEAR_CACHE_TTL_SECS: u64 = 60 * 60;
const PAST_YEAR_CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const TAG_CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTH_FULL: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteamReplay {
    pub steam_id: String,
    pub year: i32,
    pub fetched_at: u64,
    pub total_seconds: u64,
    pub total_sessions: u32,
    pub games_played: usize,
    pub new_games_played: usize,
    pub demos_played: u32,
    pub playtests_played: u32,
    pub longest_streak_days: u32,
    pub streak_start: Option<u64>,
    pub streak_game_count: usize,
    pub total_achievements: u32,
    pub rare_achievements: u32,
    pub games_with_achievements: u32,
    pub platforms: Vec<SteamReplayPlatform>,
    pub controller_pct: f32,
    pub controller_sessions: u32,
    pub top_games: Vec<SteamReplayGame>,
    pub monthly: Vec<SteamReplayMonth>,
    pub top_tags: Vec<SteamReplayTag>,
    pub release_distribution: Option<SteamReleaseDistribution>,
    pub community: SteamReplayCommunity,
    pub median_comparison: SteamReplayMedians,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteamReplayGame {
    pub appid: u32,
    pub title: String,
    pub cover_url: Option<String>,
    pub playtime_seconds: u64,
    pub share_pct: f32,
    pub sessions: u32,
    pub longest_streak_days: u32,
    pub new_this_year: bool,
    pub first_played: Option<u64>,
    pub overall_rank: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteamReplayPlatform {
    pub name: String,
    pub share_pct: f32,
    pub sessions: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteamReplayMonth {
    pub month: u32,
    pub label: String,
    pub playtime_seconds: u64,
    pub share_pct: f32,
    pub sessions: u32,
    pub game_count: usize,
    pub top_appid: Option<u32>,
    pub top_game_title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteamReplayTag {
    pub tag_id: u64,
    pub name: String,
    pub weight: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamReleaseDistribution {
    pub new_releases_pct: u32,
    pub recent_releases_pct: u32,
    pub classic_releases_pct: u32,
    pub recent_cutoff_year: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamReplayCommunity {
    pub written_reviews: u32,
    pub badges_earned: u32,
    pub friends_added: u32,
    pub gifts_sent: u32,
    pub workshop_subscriptions: u32,
    pub screenshots_shared: u32,
    pub guides_submitted: u32,
    pub forum_posts: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamReplayMedians {
    pub games_played_pct: u32,
    pub achievements_pct: u32,
    pub game_streak_pct: u32,
    pub games_played_avg: u32,
    pub achievements_avg: u32,
    pub game_streak_avg: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SteamReplayError {
    NoAccount,
    Private { steam_id: String, year: i32 },
    NotAvailable { steam_id: String, year: i32 },
    Network(String),
}

impl SteamReplay {
    pub fn web_url(&self) -> String {
        web_url(&self.steam_id, self.year)
    }

    pub fn peak_month(&self) -> Option<(String, u64, Option<String>)> {
        self.monthly
            .iter()
            .filter(|m| m.playtime_seconds > 0)
            .max_by_key(|m| m.playtime_seconds)
            .map(|m| {
                let full = MONTH_FULL
                    .get(m.month.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or(&m.label)
                    .to_owned();
                (full, m.playtime_seconds, m.top_game_title.clone())
            })
    }

    pub fn to_year_in_review(&self) -> game_sessions::YearInReview {
        let top_games: Vec<game_sessions::GamePlaytime> = self
            .top_games
            .iter()
            .take(5)
            .map(|g| game_sessions::GamePlaytime {
                game_key: format!("steam:{}", g.appid),
                title: g.title.clone(),
                total_seconds: g.playtime_seconds,
                session_count: g.sessions as usize,
                share: (g.share_pct / 100.).clamp(0., 1.),
                last_played: g.first_played.unwrap_or(0),
                beaten: false,
            })
            .collect();
        let top_game = top_games.first().cloned();
        let monthly_buckets: Vec<game_sessions::TimeBucket> = self
            .monthly
            .iter()
            .map(|m| game_sessions::TimeBucket {
                label: m.label.clone(),
                detail_label: MONTH_FULL
                    .get(m.month.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or(&m.label)
                    .to_owned(),
                seconds: m.playtime_seconds,
                sessions: m.sessions as usize,
                is_current: false,
            })
            .collect();
        let peak_month = self.peak_month().map(|(name, secs, _)| (name, secs));
        let platform_label = self
            .platforms
            .first()
            .map(|p| format!("{} · {:.0}%", p.name, p.share_pct))
            .unwrap_or_else(|| "Steam Replay".into());
        game_sessions::YearInReview {
            year: self.year,
            total_seconds: self.total_seconds,
            session_count: self.total_sessions as usize,
            unique_games: self.games_played,
            active_days: self.longest_streak_days as usize,
            longest_streak_days: self.longest_streak_days,
            longest_session: None,
            top_game,
            top_games,
            monthly_buckets,
            peak_month,
            peak_weekday: None,
            time_of_day_label: platform_label,
            beaten_count: 0,
            goal_target: None,
            milestones: Vec::new(),
            store_breakdown: Vec::new(),
            top_genres: Vec::new(),
            achievements_unlocked: self.total_achievements,
            rare_achievements: self.rare_achievements,
        }
    }

    pub fn merge_into_year_in_review(
        &self,
        review: &mut game_sessions::YearInReview,
        local_sessions: &[game_sessions::PlaySession],
        beaten_keys: &std::collections::HashSet<String>,
    ) {
        use std::collections::HashSet;

        let mut local_steam_secs = 0u64;
        let mut local_steam_sess = 0usize;
        let mut local_steam_keys: HashSet<&str> = HashSet::new();
        let mut local_steam_monthly = [0u64; 12];
        let mut local_steam_monthly_sess = [0usize; 12];

        let mut non_steam_secs = 0u64;
        let mut non_steam_sess = 0usize;
        let mut non_steam_keys: HashSet<&str> = HashSet::new();
        let mut non_steam_monthly = [0u64; 12];
        let mut non_steam_monthly_sess = [0usize; 12];
        let mut non_steam_stores: HashMap<&'static str, (u64, HashSet<&str>)> = HashMap::new();

        for s in local_sessions {
            if s.duration_seconds == 0 {
                continue;
            }
            let date = game_sessions::date_from_unix(s.started_at);
            if date.year() != self.year {
                continue;
            }
            let m = date.month0() as usize;
            let count_sess = usize::from(!s.imported);
            if s.game_key.starts_with("steam:") {
                local_steam_secs += s.duration_seconds;
                local_steam_sess += count_sess;
                local_steam_keys.insert(s.game_key.as_str());
                if m < 12 {
                    local_steam_monthly[m] += s.duration_seconds;
                    local_steam_monthly_sess[m] += count_sess;
                }
            } else {
                non_steam_secs += s.duration_seconds;
                non_steam_sess += count_sess;
                non_steam_keys.insert(s.game_key.as_str());
                if m < 12 {
                    non_steam_monthly[m] += s.duration_seconds;
                    non_steam_monthly_sess[m] += count_sess;
                }
                let store = game_sessions::stats::store_display_name(&s.game_key);
                let entry = non_steam_stores.entry(store).or_default();
                entry.0 += s.duration_seconds;
                entry.1.insert(s.game_key.as_str());
            }
        }

        let steam_secs = local_steam_secs.max(self.total_seconds);
        let steam_sess = local_steam_sess.max(self.total_sessions as usize);
        let steam_games = local_steam_keys.len().max(self.games_played);

        review.total_seconds = non_steam_secs + steam_secs;
        review.session_count = non_steam_sess + steam_sess;
        review.unique_games = non_steam_keys.len() + steam_games;
        review.longest_streak_days = review.longest_streak_days.max(self.longest_streak_days);
        review.achievements_unlocked = review.achievements_unlocked.max(self.total_achievements);
        review.rare_achievements = review.rare_achievements.max(self.rare_achievements);

        if review.monthly_buckets.len() == 12 {
            for m in 0..12 {
                let replay_m = self.monthly.get(m);
                let replay_secs = replay_m.map_or(0, |b| b.playtime_seconds);
                let replay_sess = replay_m.map_or(0, |b| b.sessions as usize);
                review.monthly_buckets[m].seconds =
                    non_steam_monthly[m] + local_steam_monthly[m].max(replay_secs);
                review.monthly_buckets[m].sessions =
                    non_steam_monthly_sess[m] + local_steam_monthly_sess[m].max(replay_sess);
            }
            review.peak_month = review
                .monthly_buckets
                .iter()
                .enumerate()
                .filter(|(_, b)| b.seconds > 0)
                .max_by_key(|(_, b)| b.seconds)
                .map(|(i, b)| (MONTH_FULL[i].to_owned(), b.seconds));
        }

        let mut merged: HashMap<String, game_sessions::GamePlaytime> = review
            .top_games
            .drain(..)
            .map(|g| (g.game_key.clone(), g))
            .collect();
        for g in &self.top_games {
            let key = format!("steam:{}", g.appid);
            let beaten = beaten_keys.contains(&key);
            merged
                .entry(key.clone())
                .and_modify(|e| {
                    e.total_seconds = e.total_seconds.max(g.playtime_seconds);
                    e.session_count = e.session_count.max(g.sessions as usize);
                    if e.title.is_empty() || e.title == key {
                        e.title = g.title.clone();
                    }
                    e.beaten = e.beaten || beaten;
                })
                .or_insert_with(|| game_sessions::GamePlaytime {
                    game_key: key,
                    title: g.title.clone(),
                    total_seconds: g.playtime_seconds,
                    session_count: g.sessions as usize,
                    share: 0.,
                    last_played: g.first_played.unwrap_or(0),
                    beaten,
                });
        }
        let mut games: Vec<game_sessions::GamePlaytime> = merged
            .into_values()
            .filter(|g| g.total_seconds > 0)
            .collect();
        games.sort_by(|a, b| {
            b.total_seconds
                .cmp(&a.total_seconds)
                .then_with(|| a.title.cmp(&b.title))
        });
        let denom = review.total_seconds.max(1) as f32;
        for g in &mut games {
            g.share = (g.total_seconds as f32 / denom).clamp(0., 1.);
        }
        review.top_game = games.first().cloned();
        review.top_games = games;

        let mut stores: Vec<game_sessions::StoreShare> = non_steam_stores
            .into_iter()
            .filter(|(_, (secs, _))| *secs > 0)
            .map(|(name, (seconds, keys))| game_sessions::StoreShare {
                name: name.to_owned(),
                seconds,
                games: keys.len(),
                share_pct: (seconds as f32 / denom) * 100.,
            })
            .collect();
        if steam_secs > 0 {
            stores.push(game_sessions::StoreShare {
                name: "Steam".into(),
                seconds: steam_secs,
                games: steam_games,
                share_pct: (steam_secs as f32 / denom) * 100.,
            });
        }
        stores.sort_by(|a, b| b.seconds.cmp(&a.seconds));
        review.store_breakdown = stores;
    }

    pub fn merge_into_period_stats(
        &self,
        stats: &mut game_sessions::PeriodStats,
        period: game_sessions::StatsPeriod,
        anchor: game_sessions::NaiveDate,
        local_sessions: &[game_sessions::PlaySession],
        beaten_keys: &std::collections::HashSet<String>,
    ) {
        use std::collections::HashSet;

        if anchor.year() != self.year {
            return;
        }
        match period {
            game_sessions::StatsPeriod::Year => {
                let mut local_steam_secs = 0u64;
                let mut local_steam_sess = 0usize;
                let mut local_steam_keys: HashSet<&str> = HashSet::new();
                let mut local_steam_monthly = [0u64; 12];
                let mut local_steam_monthly_sess = [0usize; 12];
                let mut non_steam_secs = 0u64;
                let mut non_steam_sess = 0usize;
                let mut non_steam_keys: HashSet<&str> = HashSet::new();
                let mut non_steam_monthly = [0u64; 12];
                let mut non_steam_monthly_sess = [0usize; 12];

                for s in local_sessions {
                    if s.duration_seconds == 0 {
                        continue;
                    }
                    let date = game_sessions::date_from_unix(s.started_at);
                    if date.year() != self.year {
                        continue;
                    }
                    let m = date.month0() as usize;
                    let count_sess = usize::from(!s.imported);
                    if s.game_key.starts_with("steam:") {
                        local_steam_secs += s.duration_seconds;
                        local_steam_sess += count_sess;
                        local_steam_keys.insert(s.game_key.as_str());
                        if m < 12 {
                            local_steam_monthly[m] += s.duration_seconds;
                            local_steam_monthly_sess[m] += count_sess;
                        }
                    } else {
                        non_steam_secs += s.duration_seconds;
                        non_steam_sess += count_sess;
                        non_steam_keys.insert(s.game_key.as_str());
                        if m < 12 {
                            non_steam_monthly[m] += s.duration_seconds;
                            non_steam_monthly_sess[m] += count_sess;
                        }
                    }
                }

                let steam_secs = local_steam_secs.max(self.total_seconds);
                let steam_sess = local_steam_sess.max(self.total_sessions as usize);
                let steam_games = local_steam_keys.len().max(self.games_played);

                stats.total_seconds = non_steam_secs + steam_secs;
                stats.session_count = non_steam_sess + steam_sess;
                stats.unique_games = non_steam_keys.len() + steam_games;
                if stats.session_count > 0 {
                    stats.average_session_seconds =
                        stats.total_seconds / stats.session_count as u64;
                }
                stats.streaks.longest_days =
                    stats.streaks.longest_days.max(self.longest_streak_days);

                if stats.buckets.len() == 12 {
                    for m in 0..12 {
                        let replay_m = self.monthly.get(m);
                        let replay_secs = replay_m.map_or(0, |b| b.playtime_seconds);
                        let replay_sess = replay_m.map_or(0, |b| b.sessions as usize);
                        stats.buckets[m].seconds =
                            non_steam_monthly[m] + local_steam_monthly[m].max(replay_secs);
                        stats.buckets[m].sessions =
                            non_steam_monthly_sess[m] + local_steam_monthly_sess[m].max(replay_sess);
                    }
                    stats.peak_bucket_label = stats
                        .buckets
                        .iter()
                        .filter(|b| b.seconds > 0)
                        .max_by_key(|b| b.seconds)
                        .map(|b| {
                            format!(
                                "{} ({})",
                                b.detail_label,
                                game_sessions::format_duration(b.seconds)
                            )
                        });
                }

                let mut merged: HashMap<String, game_sessions::GamePlaytime> = stats
                    .top_games
                    .drain(..)
                    .map(|g| (g.game_key.clone(), g))
                    .collect();
                for g in &self.top_games {
                    let key = format!("steam:{}", g.appid);
                    let beaten = beaten_keys.contains(&key);
                    merged
                        .entry(key.clone())
                        .and_modify(|e| {
                            e.total_seconds = e.total_seconds.max(g.playtime_seconds);
                            e.session_count = e.session_count.max(g.sessions as usize);
                            if e.title.is_empty() || e.title == key {
                                e.title = g.title.clone();
                            }
                            e.beaten = e.beaten || beaten;
                        })
                        .or_insert_with(|| game_sessions::GamePlaytime {
                            game_key: key,
                            title: g.title.clone(),
                            total_seconds: g.playtime_seconds,
                            session_count: g.sessions as usize,
                            share: 0.,
                            last_played: g.first_played.unwrap_or(0),
                            beaten,
                        });
                }
                let mut games: Vec<game_sessions::GamePlaytime> = merged
                    .into_values()
                    .filter(|g| g.total_seconds > 0)
                    .collect();
                games.sort_by(|a, b| {
                    b.total_seconds
                        .cmp(&a.total_seconds)
                        .then_with(|| a.title.cmp(&b.title))
                });
                let denom = stats.total_seconds.max(1) as f32;
                for g in &mut games {
                    g.share = (g.total_seconds as f32 / denom).clamp(0., 1.);
                }
                stats.top_games = games;
            }
            game_sessions::StatsPeriod::Month => {
                let month_idx = anchor.month0() as usize;
                let Some(replay_m) = self.monthly.get(month_idx) else {
                    return;
                };
                if replay_m.playtime_seconds == 0 {
                    return;
                }
                let mut local_steam_secs = 0u64;
                let mut local_steam_sess = 0usize;
                let mut local_steam_keys: HashSet<&str> = HashSet::new();
                let mut non_steam_secs = 0u64;
                let mut non_steam_sess = 0usize;
                let mut non_steam_keys: HashSet<&str> = HashSet::new();

                for s in local_sessions {
                    if s.duration_seconds == 0 {
                        continue;
                    }
                    let date = game_sessions::date_from_unix(s.started_at);
                    if date.year() != self.year || date.month0() as usize != month_idx {
                        continue;
                    }
                    let count_sess = usize::from(!s.imported);
                    if s.game_key.starts_with("steam:") {
                        local_steam_secs += s.duration_seconds;
                        local_steam_sess += count_sess;
                        local_steam_keys.insert(s.game_key.as_str());
                    } else {
                        non_steam_secs += s.duration_seconds;
                        non_steam_sess += count_sess;
                        non_steam_keys.insert(s.game_key.as_str());
                    }
                }

                let steam_secs = local_steam_secs.max(replay_m.playtime_seconds);
                let steam_sess = local_steam_sess.max(replay_m.sessions as usize);
                let steam_games = local_steam_keys.len().max(replay_m.game_count);
                stats.total_seconds = non_steam_secs + steam_secs;
                stats.session_count = non_steam_sess + steam_sess;
                stats.unique_games = non_steam_keys.len() + steam_games;
                if stats.session_count > 0 {
                    stats.average_session_seconds =
                        stats.total_seconds / stats.session_count as u64;
                }

                if let (Some(appid), Some(title)) =
                    (replay_m.top_appid, replay_m.top_game_title.as_ref())
                {
                    let key = format!("steam:{appid}");
                    if !stats.top_games.iter().any(|g| g.game_key == key) {
                        stats.top_games.push(game_sessions::GamePlaytime {
                            beaten: beaten_keys.contains(&key),
                            game_key: key,
                            title: title.clone(),
                            total_seconds: replay_m.playtime_seconds,
                            session_count: replay_m.sessions as usize,
                            share: 0.,
                            last_played: 0,
                        });
                    }
                }
                stats
                    .top_games
                    .sort_by(|a, b| b.total_seconds.cmp(&a.total_seconds));
                let denom = stats.total_seconds.max(1) as f32;
                for g in &mut stats.top_games {
                    g.share = (g.total_seconds as f32 / denom).clamp(0., 1.);
                }
            }
            game_sessions::StatsPeriod::Week | game_sessions::StatsPeriod::AllTime => {}
        }
    }
}

pub fn web_url(steam_id: &str, year: i32) -> String {
    format!("https://store.steampowered.com/replay/{steam_id}/{year}")
}

pub fn available_years(current_year: i32) -> Vec<i32> {
    let top = current_year.max(FIRST_STEAM_REPLAY_YEAR);
    (FIRST_STEAM_REPLAY_YEAR..=top).rev().collect()
}

pub fn detected_steam_id(report: &Report) -> Option<String> {
    if let Some(id) = report.owned_account.as_deref()
        && is_steam_id64(id)
    {
        return Some(id.to_owned());
    }
    userdata::account_configs(report)
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| is_steam_id64(id))
}

fn is_steam_id64(id: &str) -> bool {
    id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit())
}

fn cache_path(cache_root: &Path, steam_id: &str, year: i32) -> PathBuf {
    cache_root
        .join("steam-replay")
        .join(format!("{steam_id}-{year}.json"))
}

fn cache_ttl(year: i32, current_year: i32) -> u64 {
    if year < current_year {
        PAST_YEAR_CACHE_TTL_SECS
    } else {
        CURRENT_YEAR_CACHE_TTL_SECS
    }
}

pub fn load_cached(
    cache_root: &Path,
    steam_id: &str,
    year: i32,
    now: u64,
    current_year: i32,
) -> Option<SteamReplay> {
    let cached = load_any_cached(cache_root, steam_id, year)?;
    let ttl = cache_ttl(year, current_year);
    (now.saturating_sub(cached.fetched_at) < ttl).then_some(cached)
}

pub fn load_any_cached(cache_root: &Path, steam_id: &str, year: i32) -> Option<SteamReplay> {
    let bytes = fs::read(cache_path(cache_root, steam_id, year)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn cached_years(cache_root: &Path, steam_id: &str) -> Vec<i32> {
    let dir = cache_root.join("steam-replay");
    let prefix = format!("{steam_id}-");
    let mut years = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if let Some(rest) = name.strip_prefix(&prefix)
                && let Some(year_str) = rest.strip_suffix(".json")
                && let Ok(year) = year_str.parse::<i32>()
            {
                years.insert(year);
            }
        }
    }
    years.into_iter().rev().collect()
}

pub fn fetch(
    steam_id: &str,
    year: i32,
    cache_root: &Path,
    known_titles: &HashMap<u32, String>,
    force_refresh: bool,
) -> Result<SteamReplay, SteamReplayError> {
    if !is_steam_id64(steam_id) {
        return Err(SteamReplayError::NoAccount);
    }
    let now = util::unix_now();
    let current_year = game_sessions::date_from_unix(now).year();
    if !force_refresh
        && let Some(cached) = load_cached(cache_root, steam_id, year, now, current_year)
    {
        return Ok(cached);
    }
    if http::network_disabled() {
        return Err(SteamReplayError::Network(
            "Network requests are disabled".into(),
        ));
    }

    let client = http::https_only().map_err(SteamReplayError::Network)?;
    let url = format!(
        "https://api.steampowered.com/ISaleFeatureService/GetUserYearInReview/v1/?steamid={steam_id}&year={year}"
    );
    let response = client
        .get(&url)
        .timeout(Duration::from_secs(20))
        .send()
        .map_err(|_| {
            SteamReplayError::Network(
                "Could not reach Steam Replay. Check your connection and retry.".into(),
            )
        })?;
    let eresult = response
        .headers()
        .get("x-eresult")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u32>().ok());
    let error_header = response
        .headers()
        .get("x-error_message")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if !response.status().is_success() {
        return Err(SteamReplayError::Network(format!(
            "Steam Replay returned HTTP {}",
            response.status().as_u16()
        )));
    }
    let body = util::read_limited_text(response, 8 * 1024 * 1024)
        .map_err(|_| SteamReplayError::Network("Could not read Steam Replay response.".into()))?
        .ok_or_else(|| {
            SteamReplayError::Network("Steam Replay response exceeded size limit.".into())
        })?;
    let value: Value = serde_json::from_str(&body)
        .map_err(|_| SteamReplayError::Network("Steam returned invalid replay JSON.".into()))?;

    let mut replay = parse_response(&value, steam_id, year, eresult, error_header.as_deref(), now)?;

    let mut needed_appids = BTreeSet::new();
    for game in &replay.top_games {
        needed_appids.insert(game.appid);
    }
    for month in &replay.monthly {
        if let Some(appid) = month.top_appid {
            needed_appids.insert(appid);
        }
    }

    let app_meta = fetch_app_metadata(client, &needed_appids);
    let tag_names = if replay.top_tags.is_empty() {
        HashMap::new()
    } else {
        load_or_fetch_tags(client, cache_root, now)
    };
    enrich_replay(&mut replay, known_titles, &app_meta, &tag_names);

    let _ = storage::write_json(&cache_path(cache_root, steam_id, year), &replay);
    Ok(replay)
}

#[derive(Deserialize)]
struct RawEnvelope {
    response: Option<RawResponse>,
}

#[derive(Deserialize)]
struct RawResponse {
    stats: Option<RawStats>,
    distribution: Option<RawDistribution>,
}

#[derive(Deserialize)]
struct RawStats {
    playtime_stats: Option<RawPlaytimeStats>,
}

#[derive(Deserialize)]
struct RawPlaytimeStats {
    total_stats: Option<RawPlaytimeMetrics>,
    #[serde(default)]
    games: Vec<RawGame>,
    playtime_streak: Option<RawStreak>,
    #[serde(default)]
    months: Vec<RawMonth>,
    #[serde(default)]
    game_summary: Vec<RawGameSummary>,
    #[serde(default)]
    demos_played: u32,
    #[serde(default)]
    playtests_played: u32,
    summary_stats: Option<RawSummaryStats>,
    #[serde(default)]
    substantial: Option<bool>,
    tag_stats: Option<RawTagStats>,
    by_numbers: Option<RawByNumbers>,
}

#[derive(Default, Deserialize)]
struct RawPlaytimeMetrics {
    #[serde(default)]
    total_playtime_seconds: u64,
    #[serde(default)]
    total_sessions: u32,
    #[serde(default)]
    vr_sessions: u32,
    #[serde(default)]
    deck_sessions: u32,
    #[serde(default)]
    controller_sessions: u32,
    #[serde(default)]
    linux_sessions: u32,
    #[serde(default)]
    macos_sessions: u32,
    #[serde(default)]
    windows_sessions: u32,
    #[serde(default)]
    steam_machine_sessions: u32,
    #[serde(default)]
    total_playtime_percentagex100: u32,
    #[serde(default)]
    vr_playtime_percentagex100: u32,
    #[serde(default)]
    deck_playtime_percentagex100: u32,
    #[serde(default)]
    controller_playtime_percentagex100: u32,
    #[serde(default)]
    linux_playtime_percentagex100: u32,
    #[serde(default)]
    macos_playtime_percentagex100: u32,
    #[serde(default)]
    windows_playtime_percentagex100: u32,
    #[serde(default)]
    steam_machine_playtime_percentagex100: u32,
}

#[derive(Deserialize)]
struct RawGame {
    appid: u32,
    #[serde(default)]
    stats: RawPlaytimeMetrics,
    playtime_streak: Option<RawGameStreak>,
    playtime_ranks: Option<RawPlaytimeRanks>,
    rtime_first_played: Option<u64>,
}

#[derive(Deserialize)]
struct RawGameStreak {
    #[serde(default)]
    longest_consecutive_days: u32,
}

#[derive(Deserialize)]
struct RawPlaytimeRanks {
    overall_rank: Option<u32>,
}

#[derive(Deserialize)]
struct RawStreak {
    #[serde(default)]
    longest_consecutive_days: u32,
    rtime_start: Option<u64>,
    #[serde(default)]
    streak_games: Vec<Value>,
}

#[derive(Deserialize)]
struct RawMonth {
    rtime_month: i64,
    #[serde(default)]
    stats: RawPlaytimeMetrics,
    #[serde(default)]
    appid: Vec<RawMonthApp>,
    #[serde(default)]
    game_summary: Vec<RawMonthGameSummary>,
}

#[derive(Deserialize)]
struct RawMonthApp {
    appid: u32,
}

#[derive(Deserialize)]
struct RawMonthGameSummary {
    appid: u32,
    #[serde(default)]
    relative_playtime_percentagex100: u32,
}

#[derive(Deserialize)]
struct RawGameSummary {
    appid: u32,
    #[serde(default)]
    new_this_year: bool,
    #[serde(default)]
    demo: bool,
    #[serde(default)]
    playtest: bool,
}

#[derive(Default, Deserialize)]
struct RawSummaryStats {
    #[serde(default)]
    total_achievements: u32,
    #[serde(default)]
    total_games_with_achievements: u32,
    #[serde(default)]
    total_rare_achievements: u32,
}

#[derive(Deserialize)]
struct RawTagStats {
    #[serde(default)]
    stats: Vec<RawTagStat>,
}

#[derive(Deserialize)]
struct RawTagStat {
    tag_id: u64,
    #[serde(default)]
    tag_weight: f32,
}

#[derive(Default, Deserialize)]
struct RawByNumbers {
    #[serde(default)]
    screenshots_shared: u32,
    #[serde(default)]
    gifts_sent: u32,
    #[serde(default)]
    written_reviews: u32,
    #[serde(default)]
    guides_submitted: u32,
    #[serde(default)]
    badges_earned: u32,
    #[serde(default)]
    friends_added: u32,
    #[serde(default)]
    forum_posts: u32,
    #[serde(default)]
    workshop_subscriptions: u32,
    #[serde(default)]
    games_played_pct: u32,
    #[serde(default)]
    achievements_pct: u32,
    #[serde(default)]
    game_streak_pct: u32,
    #[serde(default)]
    games_played_avg: u32,
    #[serde(default)]
    achievements_avg: u32,
    #[serde(default)]
    game_streak_avg: u32,
}

#[derive(Deserialize)]
struct RawDistribution {
    #[serde(default)]
    new_releases: u32,
    #[serde(default)]
    recent_releases: u32,
    #[serde(default)]
    classic_releases: u32,
    #[serde(default)]
    recent_cutoff_year: u32,
}

pub fn parse_response(
    value: &Value,
    steam_id: &str,
    year: i32,
    eresult: Option<u32>,
    error_message: Option<&str>,
    fetched_at: u64,
) -> Result<SteamReplay, SteamReplayError> {
    if eresult == Some(15)
        || error_message.is_some_and(|m| m.to_ascii_lowercase().contains("permission"))
    {
        return Err(SteamReplayError::Private {
            steam_id: steam_id.to_owned(),
            year,
        });
    }
    let envelope: RawEnvelope = serde_json::from_value(value.clone())
        .map_err(|_| SteamReplayError::Network("Steam returned unexpected replay data.".into()))?;
    let Some(response) = envelope.response else {
        return Err(SteamReplayError::NotAvailable {
            steam_id: steam_id.to_owned(),
            year,
        });
    };
    let Some(playtime) = response.stats.and_then(|s| s.playtime_stats) else {
        return Err(SteamReplayError::NotAvailable {
            steam_id: steam_id.to_owned(),
            year,
        });
    };
    let total = playtime.total_stats.unwrap_or_default();
    if playtime.substantial == Some(false)
        || (total.total_playtime_seconds == 0 && playtime.games.is_empty())
    {
        return Err(SteamReplayError::NotAvailable {
            steam_id: steam_id.to_owned(),
            year,
        });
    }

    let mut new_by_appid = HashMap::new();
    let mut non_demo_games = 0usize;
    let mut new_games_played = 0usize;
    for summary in &playtime.game_summary {
        new_by_appid.insert(summary.appid, summary.new_this_year);
        if !summary.demo && !summary.playtest {
            non_demo_games += 1;
            if summary.new_this_year {
                new_games_played += 1;
            }
        }
    }
    let games_played = if non_demo_games > 0 {
        non_demo_games
    } else {
        playtime.game_summary.len().max(playtime.games.len())
    };

    let mut top_games: Vec<SteamReplayGame> = playtime
        .games
        .into_iter()
        .map(|g| SteamReplayGame {
            appid: g.appid,
            title: format!("Steam App {}", g.appid),
            cover_url: Some(default_cover_url(g.appid)),
            playtime_seconds: g.stats.total_playtime_seconds,
            share_pct: pct_from_x100(g.stats.total_playtime_percentagex100),
            sessions: g.stats.total_sessions,
            longest_streak_days: g
                .playtime_streak
                .map_or(0, |s| s.longest_consecutive_days),
            new_this_year: new_by_appid.get(&g.appid).copied().unwrap_or(false),
            first_played: g.rtime_first_played,
            overall_rank: g.playtime_ranks.and_then(|r| r.overall_rank),
        })
        .collect();
    top_games.sort_by(|a, b| {
        a.overall_rank
            .unwrap_or(u32::MAX)
            .cmp(&b.overall_rank.unwrap_or(u32::MAX))
            .then_with(|| b.playtime_seconds.cmp(&a.playtime_seconds))
    });

    let mut monthly_slots: [Option<SteamReplayMonth>; 12] = std::array::from_fn(|idx| {
        Some(SteamReplayMonth {
            month: (idx + 1) as u32,
            label: MONTH_SHORT[idx].to_owned(),
            playtime_seconds: 0,
            share_pct: 0.,
            sessions: 0,
            game_count: 0,
            top_appid: None,
            top_game_title: None,
        })
    });
    for m in playtime.months {
        let Some(dt) = Utc.timestamp_opt(m.rtime_month, 0).single() else {
            continue;
        };
        let month_idx = dt.month0() as usize;
        if month_idx >= 12 {
            continue;
        }
        let top_appid = m
            .game_summary
            .iter()
            .max_by_key(|g| g.relative_playtime_percentagex100)
            .map(|g| g.appid)
            .or_else(|| m.appid.first().map(|a| a.appid));
        monthly_slots[month_idx] = Some(SteamReplayMonth {
            month: (month_idx + 1) as u32,
            label: MONTH_SHORT[month_idx].to_owned(),
            playtime_seconds: m.stats.total_playtime_seconds,
            share_pct: pct_from_x100(m.stats.total_playtime_percentagex100),
            sessions: m.stats.total_sessions,
            game_count: m.game_summary.len().max(m.appid.len()),
            top_appid,
            top_game_title: None,
        });
    }
    let monthly: Vec<SteamReplayMonth> = monthly_slots.into_iter().flatten().collect();

    let mut platforms = Vec::new();
    for (name, pct_x100, sessions) in [
        (
            "Windows",
            total.windows_playtime_percentagex100,
            total.windows_sessions,
        ),
        (
            "Linux",
            total.linux_playtime_percentagex100,
            total.linux_sessions,
        ),
        (
            "Steam Deck",
            total.deck_playtime_percentagex100,
            total.deck_sessions,
        ),
        (
            "macOS",
            total.macos_playtime_percentagex100,
            total.macos_sessions,
        ),
        ("VR", total.vr_playtime_percentagex100, total.vr_sessions),
        (
            "Steam Machine",
            total.steam_machine_playtime_percentagex100,
            total.steam_machine_sessions,
        ),
    ] {
        if pct_x100 > 0 || sessions > 0 {
            platforms.push(SteamReplayPlatform {
                name: name.into(),
                share_pct: pct_from_x100(pct_x100),
                sessions,
            });
        }
    }
    platforms.sort_by(|a, b| b.share_pct.total_cmp(&a.share_pct));

    let streak = playtime.playtime_streak;
    let summary = playtime.summary_stats.unwrap_or_default();
    let by_numbers = playtime.by_numbers.unwrap_or_default();

    let mut top_tags: Vec<SteamReplayTag> = playtime
        .tag_stats
        .map(|ts| {
            ts.stats
                .into_iter()
                .map(|t| SteamReplayTag {
                    tag_id: t.tag_id,
                    name: String::new(),
                    weight: t.tag_weight,
                })
                .collect()
        })
        .unwrap_or_default();
    top_tags.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    top_tags.truncate(8);

    let release_distribution = response.distribution.and_then(|d| {
        let sum = d.new_releases + d.recent_releases + d.classic_releases;
        (sum > 0).then_some(SteamReleaseDistribution {
            new_releases_pct: d.new_releases,
            recent_releases_pct: d.recent_releases,
            classic_releases_pct: d.classic_releases,
            recent_cutoff_year: d.recent_cutoff_year,
        })
    });

    Ok(SteamReplay {
        steam_id: steam_id.to_owned(),
        year,
        fetched_at,
        total_seconds: total.total_playtime_seconds,
        total_sessions: total.total_sessions,
        games_played,
        new_games_played,
        demos_played: playtime.demos_played,
        playtests_played: playtime.playtests_played,
        longest_streak_days: streak
            .as_ref()
            .map_or(0, |s| s.longest_consecutive_days),
        streak_start: streak.as_ref().and_then(|s| s.rtime_start),
        streak_game_count: streak.as_ref().map_or(0, |s| s.streak_games.len()),
        total_achievements: summary.total_achievements,
        rare_achievements: summary.total_rare_achievements,
        games_with_achievements: summary.total_games_with_achievements,
        platforms,
        controller_pct: pct_from_x100(total.controller_playtime_percentagex100),
        controller_sessions: total.controller_sessions,
        top_games,
        monthly,
        top_tags,
        release_distribution,
        community: SteamReplayCommunity {
            written_reviews: by_numbers.written_reviews,
            badges_earned: by_numbers.badges_earned,
            friends_added: by_numbers.friends_added,
            gifts_sent: by_numbers.gifts_sent,
            workshop_subscriptions: by_numbers.workshop_subscriptions,
            screenshots_shared: by_numbers.screenshots_shared,
            guides_submitted: by_numbers.guides_submitted,
            forum_posts: by_numbers.forum_posts,
        },
        median_comparison: SteamReplayMedians {
            games_played_pct: by_numbers.games_played_pct,
            achievements_pct: by_numbers.achievements_pct,
            game_streak_pct: by_numbers.game_streak_pct,
            games_played_avg: by_numbers.games_played_avg,
            achievements_avg: by_numbers.achievements_avg,
            game_streak_avg: by_numbers.game_streak_avg,
        },
    })
}

fn pct_from_x100(value: u32) -> f32 {
    value as f32 / 100.
}

fn default_cover_url(appid: u32) -> String {
    format!(
        "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{appid}/library_600x900_2x.jpg"
    )
}

#[derive(Clone, Debug)]
struct AppMeta {
    title: Option<String>,
    cover_url: Option<String>,
}

fn enrich_replay(
    replay: &mut SteamReplay,
    known_titles: &HashMap<u32, String>,
    app_meta: &HashMap<u32, AppMeta>,
    tag_names: &HashMap<u64, String>,
) {
    for game in &mut replay.top_games {
        if let Some(title) = app_meta
            .get(&game.appid)
            .and_then(|m| m.title.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| known_titles.get(&game.appid).map(String::as_str))
        {
            game.title = title.to_owned();
        }
        if let Some(cover) = app_meta
            .get(&game.appid)
            .and_then(|m| m.cover_url.as_ref())
        {
            game.cover_url = Some(cover.clone());
        }
    }

    for month in &mut replay.monthly {
        if let Some(appid) = month.top_appid {
            let title = app_meta
                .get(&appid)
                .and_then(|m| m.title.as_deref())
                .filter(|s| !s.is_empty())
                .or_else(|| known_titles.get(&appid).map(String::as_str));
            if let Some(title) = title {
                month.top_game_title = Some(title.to_owned());
            }
        }
    }

    for tag in &mut replay.top_tags {
        if let Some(name) = tag_names.get(&tag.tag_id) {
            tag.name = name.clone();
        }
    }
    replay.top_tags.retain(|t| !t.name.is_empty());
}

fn fetch_app_metadata(
    client: &reqwest::blocking::Client,
    appids: &BTreeSet<u32>,
) -> HashMap<u32, AppMeta> {
    if appids.is_empty() {
        return HashMap::new();
    }
    let ids: Vec<Value> = appids.iter().map(|&id| json!({ "appid": id })).collect();
    let payload = json!({
        "ids": ids,
        "context": { "language": "english", "country_code": "US", "steam_realm": 1 },
        "data_request": {
            "include_assets": true,
            "include_basic_info": true
        }
    });
    let url = format!(
        "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}",
        catalog::encode(&payload.to_string())
    );
    let Ok(response) = client.get(&url).timeout(Duration::from_secs(12)).send() else {
        return HashMap::new();
    };
    if !response.status().is_success() {
        return HashMap::new();
    }
    let Ok(Some(bytes)) = util::read_limited(response, 4 * 1024 * 1024) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    let Some(items) = value
        .pointer("/response/store_items")
        .and_then(Value::as_array)
    else {
        return out;
    };
    for item in items {
        let Some(appid) = item.get("appid").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()) else {
            continue;
        };
        let title = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let cover_url = extract_cover_url(item, appid);
        out.insert(appid, AppMeta { title, cover_url });
    }
    out
}

fn extract_cover_url(item: &Value, appid: u32) -> Option<String> {
    let assets = item.get("assets")?;
    let file = ["library_capsule_2x", "library_capsule", "header"]
        .into_iter()
        .find_map(|key| {
            assets
                .get(key)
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

#[derive(Serialize, Deserialize)]
struct SteamTagCache {
    updated: u64,
    tags: HashMap<u64, String>,
}

fn load_or_fetch_tags(
    client: &reqwest::blocking::Client,
    cache_root: &Path,
    now: u64,
) -> HashMap<u64, String> {
    let path = cache_root.join("store-search/steam-tags.json");
    if let Ok(bytes) = fs::read(&path)
        && let Ok(cached) = serde_json::from_slice::<SteamTagCache>(&bytes)
        && !cached.tags.is_empty()
        && now.saturating_sub(cached.updated) < TAG_CACHE_TTL_SECS
    {
        return cached.tags;
    }
    let Ok(response) = client
        .get("https://store.steampowered.com/tagdata/populartags/english")
        .timeout(Duration::from_secs(12))
        .send()
    else {
        return HashMap::new();
    };
    if !response.status().is_success() {
        return HashMap::new();
    }
    let Ok(Some(bytes)) = util::read_limited(response, 4 * 1024 * 1024) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return HashMap::new();
    };
    let mut tags = HashMap::new();
    if let Some(items) = value.as_array() {
        for item in items {
            if let (Some(id), Some(name)) = (item["tagid"].as_u64(), item["name"].as_str()) {
                tags.insert(id, name.to_owned());
            }
        }
    }
    if !tags.is_empty() {
        let _ = storage::write_json(
            &path,
            &SteamTagCache {
                updated: now,
                tags: tags.clone(),
            },
        );
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payload() -> Value {
        json!({
            "response": {
                "stats": {
                    "account_id": 12345,
                    "year": 2026,
                    "playtime_stats": {
                        "total_stats": {
                            "total_playtime_seconds": 360000,
                            "total_sessions": 120,
                            "linux_sessions": 80,
                            "windows_sessions": 40,
                            "controller_sessions": 15,
                            "total_playtime_percentagex100": 10000,
                            "linux_playtime_percentagex100": 6250,
                            "windows_playtime_percentagex100": 3750,
                            "controller_playtime_percentagex100": 1200
                        },
                        "games": [
                            {
                                "appid": 3241660,
                                "stats": {
                                    "total_playtime_seconds": 180000,
                                    "total_sessions": 45,
                                    "total_playtime_percentagex100": 5000
                                },
                                "playtime_streak": { "longest_consecutive_days": 7 },
                                "playtime_ranks": { "overall_rank": 1 },
                                "rtime_first_played": 1775854591
                            },
                            {
                                "appid": 730,
                                "stats": {
                                    "total_playtime_seconds": 72000,
                                    "total_sessions": 20,
                                    "total_playtime_percentagex100": 2000
                                },
                                "playtime_ranks": { "overall_rank": 2 }
                            }
                        ],
                        "playtime_streak": {
                            "longest_consecutive_days": 15,
                            "rtime_start": 1773878400,
                            "streak_games": [{ "appid": 3241660 }, { "appid": 730 }]
                        },
                        "months": [
                            {
                                "rtime_month": 1767225600,
                                "stats": {
                                    "total_playtime_seconds": 90000,
                                    "total_sessions": 25,
                                    "total_playtime_percentagex100": 2500
                                },
                                "appid": [{ "appid": 730 }, { "appid": 3241660 }],
                                "game_summary": [
                                    { "appid": 730, "relative_playtime_percentagex100": 7000 },
                                    { "appid": 3241660, "relative_playtime_percentagex100": 3000 }
                                ]
                            },
                            {
                                "rtime_month": 1775001600,
                                "stats": {
                                    "total_playtime_seconds": 150000,
                                    "total_sessions": 40,
                                    "total_playtime_percentagex100": 4167
                                },
                                "appid": [{ "appid": 3241660 }],
                                "game_summary": [
                                    { "appid": 3241660, "relative_playtime_percentagex100": 10000 }
                                ]
                            }
                        ],
                        "game_summary": [
                            { "appid": 3241660, "new_this_year": true, "demo": false, "playtest": false },
                            { "appid": 730, "new_this_year": false, "demo": false, "playtest": false },
                            { "appid": 999999, "new_this_year": true, "demo": true, "playtest": false }
                        ],
                        "demos_played": 1,
                        "playtests_played": 0,
                        "summary_stats": {
                            "total_achievements": 171,
                            "total_games_with_achievements": 18,
                            "total_rare_achievements": 17
                        },
                        "substantial": true,
                        "tag_stats": {
                            "stats": [
                                { "tag_id": 1667, "tag_weight": 22.5 },
                                { "tag_id": 1685, "tag_weight": 15.0 }
                            ]
                        },
                        "by_numbers": {
                            "written_reviews": 6,
                            "badges_earned": 8,
                            "friends_added": 16,
                            "gifts_sent": 1,
                            "workshop_subscriptions": 3,
                            "games_played_pct": 94,
                            "achievements_pct": 91,
                            "game_streak_pct": 75,
                            "games_played_avg": 4,
                            "achievements_avg": 10,
                            "game_streak_avg": 6
                        }
                    }
                },
                "distribution": {
                    "new_releases": 10,
                    "recent_releases": 42,
                    "classic_releases": 46,
                    "recent_cutoff_year": 7
                }
            }
        })
    }

    #[test]
    fn parses_steam_replay_and_enriches_titles_and_tags() {
        let mut replay = parse_response(
            &sample_payload(),
            "76561198874538346",
            2026,
            Some(1),
            None,
            1_797_000_000,
        )
        .unwrap();

        assert_eq!(replay.total_seconds, 360_000);
        assert_eq!(replay.total_sessions, 120);
        assert_eq!(replay.games_played, 2);
        assert_eq!(replay.new_games_played, 1);
        assert_eq!(replay.demos_played, 1);
        assert_eq!(replay.longest_streak_days, 15);
        assert_eq!(replay.total_achievements, 171);
        assert_eq!(replay.rare_achievements, 17);
        assert_eq!(replay.platforms.len(), 2);
        assert_eq!(replay.platforms[0].name, "Linux");
        assert!((replay.platforms[0].share_pct - 62.5).abs() < 0.01);
        assert!((replay.controller_pct - 12.0).abs() < 0.01);
        assert_eq!(replay.monthly.len(), 12);
        assert_eq!(replay.monthly[0].top_appid, Some(730));
        assert_eq!(replay.monthly[3].playtime_seconds, 150_000);
        assert_eq!(replay.release_distribution.as_ref().unwrap().classic_releases_pct, 46);
        assert_eq!(replay.median_comparison.games_played_pct, 94);

        let mut known = HashMap::new();
        known.insert(730, "Counter-Strike 2".into());
        let mut meta = HashMap::new();
        meta.insert(
            3241660,
            AppMeta {
                title: Some("R.E.P.O.".into()),
                cover_url: Some("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/3241660/cover.jpg".into()),
            },
        );
        let mut tags = HashMap::new();
        tags.insert(1667, "Horror".into());
        tags.insert(1685, "Co-op".into());

        enrich_replay(&mut replay, &known, &meta, &tags);

        assert_eq!(replay.top_games[0].title, "R.E.P.O.");
        assert!(replay.top_games[0].new_this_year);
        assert_eq!(replay.top_games[1].title, "Counter-Strike 2");
        assert_eq!(replay.monthly[0].top_game_title.as_deref(), Some("Counter-Strike 2"));
        assert_eq!(replay.top_tags[0].name, "Horror");

        let (peak_month, peak_secs, peak_game) = replay.peak_month().unwrap();
        assert_eq!(peak_month, "April");
        assert_eq!(peak_secs, 150_000);
        assert_eq!(peak_game.as_deref(), Some("R.E.P.O."));

        let export_review = replay.to_year_in_review();
        assert_eq!(export_review.year, 2026);
        assert_eq!(export_review.total_seconds, 360_000);
        assert_eq!(export_review.top_game.as_ref().unwrap().title, "R.E.P.O.");
    }

    #[test]
    fn detects_private_and_missing_replays() {
        let private = parse_response(
            &json!({"response": {}}),
            "76561198874538346",
            2023,
            Some(15),
            Some("Caller does not have permission to view."),
            100,
        );
        assert_eq!(
            private,
            Err(SteamReplayError::Private {
                steam_id: "76561198874538346".into(),
                year: 2023,
            })
        );

        let missing = parse_response(
            &json!({"response": {}}),
            "76561198874538346",
            2022,
            Some(1),
            None,
            100,
        );
        assert_eq!(
            missing,
            Err(SteamReplayError::NotAvailable {
                steam_id: "76561198874538346".into(),
                year: 2022,
            })
        );
    }

    #[test]
    fn cache_respects_ttl_and_years_are_ordered_descending() {
        assert_eq!(available_years(2026), vec![2026, 2025, 2024, 2023, 2022]);

        let dir = tempfile::tempdir().unwrap();
        let replay = parse_response(
            &sample_payload(),
            "76561198874538346",
            2025,
            Some(1),
            None,
            1_000,
        )
        .unwrap();
        storage::write_json(&cache_path(dir.path(), "76561198874538346", 2025), &replay).unwrap();

        assert!(load_cached(dir.path(), "76561198874538346", 2025, 2_000, 2026).is_some());
        assert!(
            load_cached(
                dir.path(),
                "76561198874538346",
                2025,
                1_000 + PAST_YEAR_CACHE_TTL_SECS + 1,
                2026
            )
            .is_none()
        );
        assert!(load_any_cached(dir.path(), "76561198874538346", 2025).is_some());
        assert_eq!(cached_years(dir.path(), "76561198874538346"), vec![2025]);
    }

    #[test]
    fn merges_steam_replay_with_local_non_steam_sessions_without_double_counting() {
        let mut replay = parse_response(
            &sample_payload(),
            "76561198874538346",
            2026,
            Some(1),
            None,
            1_797_000_000,
        )
        .unwrap();
        let mut known = HashMap::new();
        known.insert(730, "Counter-Strike 2".into());
        known.insert(3241660, "R.E.P.O.".into());
        enrich_replay(&mut replay, &known, &HashMap::new(), &HashMap::new());

        let jan_ts = Utc.with_ymd_and_hms(2026, 1, 15, 20, 0, 0).unwrap().timestamp() as u64;
        let local = vec![
            game_sessions::PlaySession {
                id: "s1".into(),
                game_key: "epic:fortnite".into(),
                title: "Fortnite".into(),
                started_at: jan_ts,
                ended_at: jan_ts + 36_000,
                duration_seconds: 36_000,
                imported: false,
            },
            game_sessions::PlaySession {
                id: "s2".into(),
                game_key: "steam:3241660".into(),
                title: "R.E.P.O.".into(),
                started_at: jan_ts,
                ended_at: jan_ts + 7_200,
                duration_seconds: 7_200,
                imported: false,
            },
        ];
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let titles = HashMap::new();
        let goals = std::collections::BTreeMap::new();
        let mut review = game_sessions::year_in_review(&local, 2026, today, &goals, &titles);
        let beaten = std::collections::HashSet::new();
        replay.merge_into_year_in_review(&mut review, &local, &beaten);

        assert_eq!(review.total_seconds, 360_000 + 36_000);
        assert_eq!(review.session_count, 121);
        assert_eq!(review.unique_games, 3);
        assert_eq!(review.monthly_buckets[0].seconds, 90_000 + 36_000);
        assert_eq!(review.store_breakdown.len(), 2);
        assert_eq!(review.store_breakdown[0].name, "Steam");
        assert_eq!(review.store_breakdown[1].name, "Epic Games");
        assert_eq!(review.top_games[0].game_key, "steam:3241660");
        assert_eq!(review.top_games[0].total_seconds, 180_000);

        let mut dec_stats = game_sessions::aggregate_period(
            &local,
            game_sessions::StatsPeriod::Month,
            chrono::NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
            today,
            &goals,
            &titles,
        );
        replay.merge_into_period_stats(
            &mut dec_stats,
            game_sessions::StatsPeriod::Month,
            chrono::NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
            &local,
            &beaten,
        );
        assert_eq!(dec_stats.total_seconds, 90_000 + 36_000);
        assert_eq!(dec_stats.session_count, 26);
    }
}
