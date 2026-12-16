use super::{array, get_json, http};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex},
};

const GLOBAL_CHARTS_TTL_SECS: u64 = 15 * 60;
const STEAMSPY_TTL_SECS: u64 = 24 * 60 * 60;
const HOUR_SECS: u64 = 3_600;
const DAY_SECS: u64 = 86_400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartRange {
    Hours24,
    #[default]
    Days7,
    Days30,
    Year1,
    All,
}

impl ChartRange {
    pub const ALL: [Self; 5] = [
        Self::Hours24,
        Self::Days7,
        Self::Days30,
        Self::Year1,
        Self::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::Year1 => "1y",
            Self::All => "All",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChartPoint {
    pub timestamp_secs: u64,
    pub players: u64,
    pub label: String,
    pub detail_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamRank {
    pub rank: u32,
    pub last_week_rank: Option<u32>,
    pub peak_in_game: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamDeckRank {
    pub rank: u32,
    pub last_period_rank: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewMonth {
    pub timestamp_secs: u64,
    pub label: String,
    pub positive: u64,
    pub negative: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewMomentum {
    pub months: Vec<ReviewMonth>,
    pub recent_positive_pct: Option<f32>,
    pub all_time_positive_pct: Option<f32>,
    pub total_reviews: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunityPlaytime {
    pub median_minutes: u64,
    pub average_minutes: u64,
    pub two_weeks_median_minutes: u64,
    pub owners_range: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeakWindow {
    pub start_hour: u8,
    pub end_hour: u8,
    pub avg_players: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GameLiveStats {
    pub appid: String,
    pub current_players: Option<u64>,
    pub peak_24h: Option<u64>,
    pub all_time_peak: Option<u64>,
    pub all_time_peak_label: Option<String>,
    pub avg_7d: Option<u64>,
    pub trend_7d_pct: Option<f32>,
    pub peak_window: Option<PeakWindow>,
    pub steam_rank: Option<SteamRank>,
    pub deck_rank: Option<SteamDeckRank>,
    pub history: Vec<(u64, u64)>,
    pub reviews: Option<ReviewMomentum>,
    pub playtime: Option<CommunityPlaytime>,
    pub fetched_at: u64,
}

#[derive(Clone, Default)]
struct GlobalCharts {
    fetched_at: u64,
    steam_ranks: HashMap<u32, SteamRank>,
    deck_ranks: HashMap<u32, SteamDeckRank>,
}

struct CachedSteamSpy {
    fetched_at: u64,
    data: Option<CommunityPlaytime>,
}

static GLOBAL_CHARTS: LazyLock<Mutex<Option<GlobalCharts>>> = LazyLock::new(|| Mutex::new(None));
static STEAMSPY_CACHE: LazyLock<Mutex<HashMap<String, CachedSteamSpy>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn fetch_current_players(client: &Client, appid: &str) -> Option<u64> {
    let value = get_json(
        client,
        &format!(
            "https://api.steampowered.com/ISteamUserStats/GetNumberOfCurrentPlayers/v1/?appid={appid}"
        ),
    )
    .ok()?;
    let response = &value["response"];
    (response["result"].as_u64() == Some(1))
        .then(|| response["player_count"].as_u64())
        .flatten()
        .filter(|&n| n > 0)
}

pub fn resolve_steam_appid(
    game: &crate::model::LibraryGame,
    details: Option<&super::Details>,
) -> Option<String> {
    if let Some(id) = details.and_then(|d| d.steam_appid.clone()) {
        return Some(id);
    }
    if let Some(id) = game.metadata_steam_appid {
        return Some(id.to_string());
    }
    if game.store == "steam" {
        return Some(game.id.clone());
    }
    if game.store == "wargaming"
        && let Some(id) = crate::adapters::wargaming_steam_app(&game.id)
    {
        return Some(id.to_owned());
    }
    details
        .and_then(|d| d.steam_reviews.as_ref())
        .map(|r| r.appid.clone())
}

pub fn fetch(appid: &str, force_refresh: bool) -> Result<GameLiveStats, String> {
    let appid = appid.trim();
    if appid.is_empty() || !appid.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Invalid Steam app ID.".into());
    }
    if crate::http::network_disabled() {
        return Err("Online stats are unavailable while offline.".into());
    }
    let client = http()?;
    let now = crate::util::unix_now();
    let appid_num = appid.parse::<u32>().ok();

    let (current, history, ranks, reviews, playtime) = std::thread::scope(|scope| {
        let current = scope.spawn(|| fetch_current_players(client, appid));
        let history = scope.spawn(|| fetch_steamcharts_history(client, appid));
        let ranks = scope.spawn(|| {
            appid_num.map(|id| lookup_global_ranks(client, id, now, force_refresh))
        });
        let reviews = scope.spawn(|| fetch_review_momentum(client, appid));
        let playtime = scope.spawn(|| fetch_community_playtime(client, appid, now, force_refresh));
        (
            current.join().ok().flatten(),
            history.join().ok().unwrap_or_default(),
            ranks.join().ok().flatten(),
            reviews.join().ok().flatten(),
            playtime.join().ok().flatten(),
        )
    });

    let (steam_rank, deck_rank) = ranks.unwrap_or((None, None));
    let mut stats = assemble_live_stats(
        appid.to_owned(),
        current,
        history,
        steam_rank,
        deck_rank,
        reviews,
        playtime,
        now,
    );
    if stats.current_players.is_none()
        && stats.history.is_empty()
        && stats.reviews.is_none()
        && stats.playtime.is_none()
        && stats.steam_rank.is_none()
    {
        return Err("Live stats are unavailable for this game right now.".into());
    }
    if let (Some(live), Some(peak)) = (stats.current_players, stats.peak_24h)
        && live > peak
    {
        stats.peak_24h = Some(live);
    }
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
fn assemble_live_stats(
    appid: String,
    current_players: Option<u64>,
    history: Vec<(u64, u64)>,
    steam_rank: Option<SteamRank>,
    deck_rank: Option<SteamDeckRank>,
    reviews: Option<ReviewMomentum>,
    playtime: Option<CommunityPlaytime>,
    fetched_at: u64,
) -> GameLiveStats {
    let latest_ts = history.last().map(|(ts, _)| *ts).unwrap_or(fetched_at);
    let history_peak_24h = history
        .iter()
        .filter(|(ts, _)| *ts >= latest_ts.saturating_sub(DAY_SECS))
        .map(|(_, v)| *v)
        .max();
    let rank_peak = steam_rank.as_ref().and_then(|r| r.peak_in_game);
    let peak_24h = match (rank_peak, history_peak_24h) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };

    let all_time_entry = history.iter().max_by_key(|(_, v)| *v).copied();
    let (all_time_peak, all_time_peak_label) = match all_time_entry {
        Some((ts, count)) => (Some(count), Some(format_month_year(ts))),
        None => (None, None),
    };

    let (avg_7d, trend_7d_pct) = compute_7d_trend(&history, latest_ts);
    let peak_window = compute_local_peak_window(&history, latest_ts);

    GameLiveStats {
        appid,
        current_players,
        peak_24h,
        all_time_peak,
        all_time_peak_label,
        avg_7d,
        trend_7d_pct,
        peak_window,
        steam_rank,
        deck_rank,
        history,
        reviews,
        playtime,
        fetched_at,
    }
}

impl GameLiveStats {
    pub fn series(&self, range: ChartRange) -> Vec<ChartPoint> {
        build_series(&self.history, range)
    }
}

fn fetch_steamcharts_history(client: &Client, appid: &str) -> Vec<(u64, u64)> {
    let Ok(value) = get_json(
        client,
        &format!("https://steamcharts.com/app/{appid}/chart-data.json"),
    ) else {
        return Vec::new();
    };
    parse_steamcharts_points(&value)
}

fn parse_steamcharts_points(value: &Value) -> Vec<(u64, u64)> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut points: Vec<(u64, u64)> = entries
        .iter()
        .filter_map(|row| {
            let arr = row.as_array()?;
            let ts_ms = arr.first()?.as_u64()?;
            let players = arr.get(1)?.as_u64()?;
            (players > 0).then_some((ts_ms / 1_000, players))
        })
        .collect();
    points.sort_unstable_by_key(|(ts, _)| *ts);
    points.dedup_by_key(|(ts, _)| *ts);
    points
}

fn lookup_global_ranks(
    client: &Client,
    appid: u32,
    now: u64,
    force_refresh: bool,
) -> (Option<SteamRank>, Option<SteamDeckRank>) {
    if !force_refresh
        && let Ok(guard) = GLOBAL_CHARTS.lock()
        && let Some(cached) = guard.as_ref()
        && now.saturating_sub(cached.fetched_at) < GLOBAL_CHARTS_TTL_SECS
    {
        return (
            cached.steam_ranks.get(&appid).cloned(),
            cached.deck_ranks.get(&appid).cloned(),
        );
    }

    let (concurrent, most_played, deck) = std::thread::scope(|scope| {
        let concurrent = scope.spawn(|| {
            get_json(
                client,
                "https://api.steampowered.com/ISteamChartsService/GetGamesByConcurrentPlayers/v1/",
            )
            .ok()
        });
        let most_played = scope.spawn(|| {
            get_json(
                client,
                "https://api.steampowered.com/ISteamChartsService/GetMostPlayedGames/v1/",
            )
            .ok()
        });
        let deck = scope.spawn(|| {
            get_json(
                client,
                "https://api.steampowered.com/ISteamChartsService/GetMostPlayedSteamDeckGames/v1/?input_json=%7B%22top_played_period%22%3A1%7D",
            )
            .ok()
        });
        (
            concurrent.join().ok().flatten(),
            most_played.join().ok().flatten(),
            deck.join().ok().flatten(),
        )
    });

    let fresh = parse_global_charts(
        concurrent.as_ref(),
        most_played.as_ref(),
        deck.as_ref(),
        now,
    );
    let result = (
        fresh.steam_ranks.get(&appid).cloned(),
        fresh.deck_ranks.get(&appid).cloned(),
    );
    if (!fresh.steam_ranks.is_empty() || !fresh.deck_ranks.is_empty())
        && let Ok(mut guard) = GLOBAL_CHARTS.lock()
    {
        *guard = Some(fresh);
    }
    result
}

fn parse_global_charts(
    concurrent: Option<&Value>,
    most_played: Option<&Value>,
    deck: Option<&Value>,
    fetched_at: u64,
) -> GlobalCharts {
    let mut weekly_last_rank: HashMap<u32, u32> = HashMap::new();
    let mut weekly_ranks: HashMap<u32, SteamRank> = HashMap::new();
    if let Some(val) = most_played {
        for row in array(&val["response"], "ranks") {
            let Some(appid) = row["appid"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let Some(rank) = row["rank"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let last_week = row["last_week_rank"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&r| r > 0);
            if let Some(prev) = last_week {
                weekly_last_rank.insert(appid, prev);
            }
            weekly_ranks.insert(
                appid,
                SteamRank {
                    rank,
                    last_week_rank: last_week,
                    peak_in_game: row["peak_in_game"].as_u64().filter(|&v| v > 0),
                },
            );
        }
    }

    let mut steam_ranks = weekly_ranks;
    if let Some(val) = concurrent {
        for row in array(&val["response"], "ranks") {
            let Some(appid) = row["appid"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let Some(rank) = row["rank"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            steam_ranks.insert(
                appid,
                SteamRank {
                    rank,
                    last_week_rank: weekly_last_rank.get(&appid).copied(),
                    peak_in_game: row["peak_in_game"].as_u64().filter(|&v| v > 0),
                },
            );
        }
    }

    let mut deck_ranks = HashMap::new();
    if let Some(val) = deck {
        for row in array(&val["response"], "ranks") {
            let Some(appid) = row["appid"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let Some(rank) = row["rank"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            deck_ranks.insert(
                appid,
                SteamDeckRank {
                    rank,
                    last_period_rank: row["last_period_rank"]
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&r| r > 0),
                },
            );
        }
    }

    GlobalCharts {
        fetched_at,
        steam_ranks,
        deck_ranks,
    }
}

fn fetch_review_momentum(client: &Client, appid: &str) -> Option<ReviewMomentum> {
    let value = get_json(
        client,
        &format!("https://store.steampowered.com/appreviewhistogram/{appid}?l=english"),
    )
    .ok()?;
    parse_review_momentum(&value)
}

fn parse_review_momentum(value: &Value) -> Option<ReviewMomentum> {
    if value["success"].as_u64() != Some(1) {
        return None;
    }
    let results = &value["results"];
    let rollups = array(results, "rollups");
    if rollups.is_empty() {
        return None;
    }

    let mut all_up = 0u64;
    let mut all_down = 0u64;
    let mut parsed = Vec::with_capacity(rollups.len());
    for row in rollups {
        let Some(date) = row["date"].as_u64() else {
            continue;
        };
        let up = row["recommendations_up"].as_u64().unwrap_or(0);
        let down = row["recommendations_down"].as_u64().unwrap_or(0);
        all_up = all_up.saturating_add(up);
        all_down = all_down.saturating_add(down);
        parsed.push(ReviewMonth {
            timestamp_secs: date,
            label: format_month_short(date),
            positive: up,
            negative: down,
        });
    }
    let total_reviews = all_up.saturating_add(all_down);
    if total_reviews == 0 {
        return None;
    }

    let mut recent_up = 0u64;
    let mut recent_down = 0u64;
    for row in array(results, "recent") {
        recent_up = recent_up.saturating_add(row["recommendations_up"].as_u64().unwrap_or(0));
        recent_down = recent_down.saturating_add(row["recommendations_down"].as_u64().unwrap_or(0));
    }
    let recent_total = recent_up.saturating_add(recent_down);
    let recent_positive_pct = (recent_total > 0)
        .then(|| (recent_up as f32 / recent_total as f32) * 100.0);
    let all_time_positive_pct = Some((all_up as f32 / total_reviews as f32) * 100.0);

    let start = parsed.len().saturating_sub(12);
    let months = parsed[start..].to_vec();

    Some(ReviewMomentum {
        months,
        recent_positive_pct,
        all_time_positive_pct,
        total_reviews,
    })
}

fn fetch_community_playtime(
    client: &Client,
    appid: &str,
    now: u64,
    force_refresh: bool,
) -> Option<CommunityPlaytime> {
    if !force_refresh
        && let Ok(guard) = STEAMSPY_CACHE.lock()
        && let Some(cached) = guard.get(appid)
        && now.saturating_sub(cached.fetched_at) < STEAMSPY_TTL_SECS
    {
        return cached.data.clone();
    }
    let value = get_json(
        client,
        &format!("https://steamspy.com/api.php?request=appdetails&appid={appid}"),
    )
    .ok();
    let parsed = value.as_ref().and_then(parse_steamspy);
    if value.is_some()
        && let Ok(mut guard) = STEAMSPY_CACHE.lock()
    {
        guard.insert(
            appid.to_owned(),
            CachedSteamSpy {
                fetched_at: now,
                data: parsed.clone(),
            },
        );
    }
    parsed
}

fn parse_steamspy(value: &Value) -> Option<CommunityPlaytime> {
    let median_minutes = value["median_forever"].as_u64().unwrap_or(0);
    let average_minutes = value["average_forever"].as_u64().unwrap_or(0);
    let two_weeks_median_minutes = value["median_2weeks"].as_u64().unwrap_or(0);
    let owners_range = value["owners"]
        .as_str()
        .and_then(compact_owners_range);
    if median_minutes == 0 && average_minutes == 0 && owners_range.is_none() {
        return None;
    }
    Some(CommunityPlaytime {
        median_minutes,
        average_minutes,
        two_weeks_median_minutes,
        owners_range,
    })
}

fn compact_owners_range(raw: &str) -> Option<String> {
    let (low, high) = raw.split_once("..")?;
    let lo = parse_comma_u64(low)?;
    let hi = parse_comma_u64(high)?;
    if hi == 0 {
        return None;
    }
    Some(format!("{}–{}", format_compact_count(lo), format_compact_count(hi)))
}

fn parse_comma_u64(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        let m = n as f64 / 1_000_000.0;
        if (m * 10.0).round() % 10.0 == 0.0 {
            format!("{m:.0}M")
        } else {
            format!("{m:.1}M")
        }
    } else if n >= 1_000 {
        let k = n as f64 / 1_000.0;
        if (k * 10.0).round() % 10.0 == 0.0 {
            format!("{k:.0}k")
        } else {
            format!("{k:.1}k")
        }
    } else {
        n.to_string()
    }
}

fn compute_7d_trend(history: &[(u64, u64)], latest_ts: u64) -> (Option<u64>, Option<f32>) {
    let current_start = latest_ts.saturating_sub(7 * DAY_SECS);
    let prev_start = latest_ts.saturating_sub(14 * DAY_SECS);
    let (mut cur_sum, mut cur_n) = (0u128, 0u64);
    let (mut prev_sum, mut prev_n) = (0u128, 0u64);
    for &(ts, players) in history {
        if ts > current_start {
            cur_sum += players as u128;
            cur_n += 1;
        } else if ts > prev_start {
            prev_sum += players as u128;
            prev_n += 1;
        }
    }
    if cur_n < 12 {
        return (None, None);
    }
    let avg_7d = (cur_sum / cur_n as u128) as u64;
    let trend = (prev_n >= 12).then(|| {
        let prev_avg = (prev_sum / prev_n as u128) as f64;
        if prev_avg > 0.0 {
            Some((((avg_7d as f64 - prev_avg) / prev_avg) * 100.0) as f32)
        } else {
            None
        }
    }).flatten();
    (Some(avg_7d), trend)
}

fn compute_local_peak_window(history: &[(u64, u64)], latest_ts: u64) -> Option<PeakWindow> {
    let cutoff = latest_ts.saturating_sub(7 * DAY_SECS);
    let mut sums = [0u128; 24];
    let mut counts = [0u64; 24];
    for &(ts, players) in history {
        if ts < cutoff {
            continue;
        }
        if let Some(dt) = local_datetime(ts) {
            let h = dt.hour() as usize;
            sums[h] += players as u128;
            counts[h] += 1;
        }
    }
    let avgs: Vec<Option<u64>> = (0..24)
        .map(|h| (counts[h] >= 2).then(|| (sums[h] / counts[h] as u128) as u64))
        .collect();
    if avgs.iter().filter(|a| a.is_some()).count() < 12 {
        return None;
    }
    let mut best_start = 0usize;
    let mut best_avg = 0u64;
    for start in 0..24 {
        let mut w_sum = 0u64;
        let mut w_n = 0u64;
        for offset in 0..3 {
            if let Some(v) = avgs[(start + offset) % 24] {
                w_sum += v;
                w_n += 1;
            }
        }
        if w_n == 3 {
            let avg = w_sum / 3;
            if avg > best_avg {
                best_avg = avg;
                best_start = start;
            }
        }
    }
    (best_avg > 0).then_some(PeakWindow {
        start_hour: best_start as u8,
        end_hour: ((best_start + 3) % 24) as u8,
        avg_players: best_avg,
    })
}

fn build_series(history: &[(u64, u64)], range: ChartRange) -> Vec<ChartPoint> {
    let Some(&(latest_ts, _)) = history.last() else {
        return Vec::new();
    };
    match range {
        ChartRange::Hours24 => {
            let cutoff = latest_ts.saturating_sub(DAY_SECS);
            let mut buckets: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
            for &(ts, players) in history.iter().filter(|(ts, _)| *ts >= cutoff) {
                let key = ts / HOUR_SECS;
                buckets
                    .entry(key)
                    .and_modify(|e| {
                        if players > e.1 {
                            *e = (ts, players);
                        }
                    })
                    .or_insert((ts, players));
            }
            buckets
                .into_values()
                .map(|(ts, players)| ChartPoint {
                    timestamp_secs: ts,
                    players,
                    label: format_hour_local(ts),
                    detail_label: format_day_hour_local(ts),
                })
                .collect()
        }
        ChartRange::Days7 => {
            let cutoff = latest_ts.saturating_sub(7 * DAY_SECS);
            let bucket_secs = 6 * HOUR_SECS;
            let mut buckets: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
            for &(ts, players) in history.iter().filter(|(ts, _)| *ts >= cutoff) {
                let key = ts / bucket_secs;
                buckets
                    .entry(key)
                    .and_modify(|e| {
                        if players > e.1 {
                            *e = (ts, players);
                        }
                    })
                    .or_insert((ts, players));
            }
            buckets
                .into_values()
                .map(|(ts, players)| ChartPoint {
                    timestamp_secs: ts,
                    players,
                    label: format_month_day(ts),
                    detail_label: format_day_hour_local(ts),
                })
                .collect()
        }
        ChartRange::Days30 => {
            let cutoff = latest_ts.saturating_sub(30 * DAY_SECS);
            let mut buckets: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
            for &(ts, players) in history.iter().filter(|(ts, _)| *ts >= cutoff) {
                let key = ts / DAY_SECS;
                buckets
                    .entry(key)
                    .and_modify(|e| {
                        if players > e.1 {
                            *e = (ts, players);
                        }
                    })
                    .or_insert((ts, players));
            }
            buckets
                .into_values()
                .map(|(ts, players)| ChartPoint {
                    timestamp_secs: ts,
                    players,
                    label: format_month_day(ts),
                    detail_label: format_month_day(ts),
                })
                .collect()
        }
        ChartRange::Year1 => {
            let cutoff = latest_ts.saturating_sub(365 * DAY_SECS);
            let filtered: Vec<(u64, u64)> = history
                .iter()
                .copied()
                .filter(|(ts, _)| *ts >= cutoff)
                .collect();
            let mut by_month: BTreeMap<(i32, u32), (u64, u64)> = BTreeMap::new();
            for (ts, players) in filtered {
                if let Some(dt) = utc_datetime(ts) {
                    let key = (dt.year(), dt.month());
                    by_month
                        .entry(key)
                        .and_modify(|e| {
                            if players > e.1 {
                                *e = (ts, players);
                            }
                        })
                        .or_insert((ts, players));
                }
            }
            by_month
                .into_values()
                .map(|(ts, players)| ChartPoint {
                    timestamp_secs: ts,
                    players,
                    label: format_month_short(ts),
                    detail_label: format_month_year(ts),
                })
                .collect()
        }
        ChartRange::All => {
            let mut by_month: BTreeMap<(i32, u32), (u64, u64)> = BTreeMap::new();
            for &(ts, players) in history {
                if let Some(dt) = utc_datetime(ts) {
                    let key = (dt.year(), dt.month());
                    by_month
                        .entry(key)
                        .and_modify(|e| {
                            if players > e.1 {
                                *e = (ts, players);
                            }
                        })
                        .or_insert((ts, players));
                }
            }
            let monthly: Vec<(u64, u64)> = by_month.into_values().collect();
            downsample_peaks(&monthly, 36)
                .into_iter()
                .map(|(ts, players)| ChartPoint {
                    timestamp_secs: ts,
                    players,
                    label: format_month_year(ts),
                    detail_label: format_month_year(ts),
                })
                .collect()
        }
    }
}

fn downsample_peaks(points: &[(u64, u64)], max_buckets: usize) -> Vec<(u64, u64)> {
    if points.len() <= max_buckets || max_buckets == 0 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(max_buckets);
    for i in 0..max_buckets {
        let start = i * points.len() / max_buckets;
        let end = ((i + 1) * points.len() / max_buckets).max(start + 1);
        if let Some(&peak) = points[start..end].iter().max_by_key(|(_, v)| *v) {
            out.push(peak);
        }
    }
    out
}

fn utc_datetime(ts: u64) -> Option<DateTime<Utc>> {
    Utc.timestamp_opt(ts as i64, 0).single()
}

fn local_datetime(ts: u64) -> Option<DateTime<Local>> {
    utc_datetime(ts).map(|dt| dt.with_timezone(&Local))
}

fn month_abbr(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

fn format_month_short(ts: u64) -> String {
    utc_datetime(ts)
        .map(|dt| month_abbr(dt.month()).to_owned())
        .unwrap_or_default()
}

fn format_month_year(ts: u64) -> String {
    utc_datetime(ts)
        .map(|dt| format!("{} {}", month_abbr(dt.month()), dt.year()))
        .unwrap_or_default()
}

fn format_month_day(ts: u64) -> String {
    local_datetime(ts)
        .map(|dt| format!("{} {}", month_abbr(dt.month()), dt.day()))
        .unwrap_or_default()
}

fn format_hour_local(ts: u64) -> String {
    local_datetime(ts)
        .map(|dt| format!("{:02}:00", dt.hour()))
        .unwrap_or_default()
}

fn format_day_hour_local(ts: u64) -> String {
    local_datetime(ts)
        .map(|dt| format!("{} {} · {:02}:00", month_abbr(dt.month()), dt.day(), dt.hour()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn steamcharts_parser_filters_zero_dropouts_and_sorts() {
        let raw = json!([
            [1_700_007_200_000u64, 1500],
            [1_700_003_600_000u64, 0],
            [1_700_000_000_000u64, 1200],
            [1_700_007_200_000u64, 1500]
        ]);
        let points = parse_steamcharts_points(&raw);
        assert_eq!(points, vec![(1_700_000_000, 1200), (1_700_007_200, 1500)]);
    }

    #[test]
    fn seven_day_trend_compares_strictly_hourly_windows() {
        let base = 1_750_000_000u64;
        let mut history = Vec::new();
        for h in 0..(14 * 24) {
            let ts = base + h * HOUR_SECS;
            let players = if h < 7 * 24 { 1_000 } else { 1_250 };
            history.push((ts, players));
        }
        let latest = history.last().unwrap().0;
        let (avg, trend) = compute_7d_trend(&history, latest);
        assert_eq!(avg, Some(1_250));
        assert!((trend.unwrap() - 25.0).abs() < 0.2);
    }

    #[test]
    fn downsample_peaks_preserves_major_historical_spikes() {
        let mut monthly = Vec::new();
        for m in 0..72u64 {
            let players = if m == 28 { 780_000 } else { 40_000 };
            monthly.push((1_640_000_000 + m * 30 * DAY_SECS, players));
        }
        let sampled = downsample_peaks(&monthly, 36);
        assert_eq!(sampled.len(), 36);
        assert!(sampled.iter().any(|(_, v)| *v == 780_000));
    }

    #[test]
    fn review_momentum_parses_last_12_months_and_percentages() {
        let payload = json!({
            "success": 1,
            "results": {
                "rollups": [
                    {"date": 1704067200, "recommendations_up": 900, "recommendations_down": 100},
                    {"date": 1706745600, "recommendations_up": 800, "recommendations_down": 200}
                ],
                "recent": [
                    {"date": 1709251200, "recommendations_up": 95, "recommendations_down": 5}
                ]
            }
        });
        let momentum = parse_review_momentum(&payload).unwrap();
        assert_eq!(momentum.months.len(), 2);
        assert_eq!(momentum.total_reviews, 2_000);
        assert!((momentum.all_time_positive_pct.unwrap() - 85.0).abs() < 0.01);
        assert!((momentum.recent_positive_pct.unwrap() - 95.0).abs() < 0.01);
    }

    #[test]
    fn steamspy_parser_compacts_owners_and_minutes() {
        let payload = json!({
            "owners": "20,000,000 .. 50,000,000",
            "median_forever": 6154,
            "average_forever": 9423,
            "median_2weeks": 132
        });
        let playtime = parse_steamspy(&payload).unwrap();
        assert_eq!(playtime.owners_range.as_deref(), Some("20M–50M"));
        assert_eq!(playtime.median_minutes, 6154);
        assert_eq!(playtime.average_minutes, 9423);
        assert_eq!(playtime.two_weeks_median_minutes, 132);
    }

    #[test]
    fn global_charts_merges_live_rank_with_weekly_delta_and_deck_rank() {
        let concurrent = json!({
            "response": {
                "ranks": [{"rank": 12, "appid": 1245620, "concurrent_in_game": 24000, "peak_in_game": 31305}]
            }
        });
        let most_played = json!({
            "response": {
                "ranks": [{"rank": 15, "appid": 1245620, "last_week_rank": 18, "peak_in_game": 31000}]
            }
        });
        let deck = json!({
            "response": {
                "ranks": [{"rank": 7, "appid": 1245620, "last_period_rank": 9}]
            }
        });
        let parsed = parse_global_charts(Some(&concurrent), Some(&most_played), Some(&deck), 100);
        let steam = parsed.steam_ranks.get(&1245620).unwrap();
        assert_eq!(steam.rank, 12);
        assert_eq!(steam.last_week_rank, Some(18));
        assert_eq!(steam.peak_in_game, Some(31305));
        let deck_rank = parsed.deck_ranks.get(&1245620).unwrap();
        assert_eq!(deck_rank.rank, 7);
        assert_eq!(deck_rank.last_period_rank, Some(9));
    }

    #[test]
    fn series_handles_all_ranges_without_panicking() {
        let now = 1_797_156_000u64;
        let mut history = Vec::new();
        for m in 0..14u64 {
            history.push((now - (14 - m) * 30 * DAY_SECS, 50_000 + m * 1_000));
        }
        for h in 0..(14 * 24) {
            history.push((now - (14 * 24 - h) * HOUR_SECS, 20_000 + (h % 24) * 400));
        }
        let stats = assemble_live_stats(
            "1245620".into(),
            Some(24_000),
            history,
            None,
            None,
            None,
            None,
            now,
        );
        for range in ChartRange::ALL {
            assert!(!stats.series(range).is_empty(), "empty series for {range:?}");
        }
        assert!(stats.peak_window.is_some());
    }
}
