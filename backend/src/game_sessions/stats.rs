use super::history::{PlaySession, YearlyGoal};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Timelike, Utc};
use std::collections::{BTreeMap, BTreeSet, HashMap};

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
const WEEKDAY_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const WEEKDAY_FULL: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatsPeriod {
    Week,
    Month,
    Year,
    AllTime,
}

impl StatsPeriod {
    pub const ALL: [Self; 4] = [Self::Week, Self::Month, Self::Year, Self::AllTime];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Year => "Year",
            Self::AllTime => "All time",
        }
    }

    pub fn step(self, anchor: NaiveDate, delta: i32) -> NaiveDate {
        match self {
            Self::Week => anchor + Duration::days(i64::from(delta) * 7),
            Self::Month => add_months(anchor, delta),
            Self::Year => {
                NaiveDate::from_ymd_opt(anchor.year() + delta, 1, 1).unwrap_or(anchor)
            }
            Self::AllTime => anchor,
        }
    }

    pub fn can_step_forward(self, anchor: NaiveDate, today: NaiveDate) -> bool {
        let Some((_, end)) = period_bounds(self, anchor) else {
            return false;
        };
        end <= today
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeBucket {
    pub label: String,
    pub detail_label: String,
    pub seconds: u64,
    pub sessions: usize,
    pub is_current: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GamePlaytime {
    pub game_key: String,
    pub title: String,
    pub total_seconds: u64,
    pub session_count: usize,
    pub share: f32,
    pub last_played: u64,
    pub beaten: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreakSummary {
    pub current_days: u32,
    pub longest_days: u32,
    pub longest_start: Option<NaiveDate>,
    pub longest_end: Option<NaiveDate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Milestone {
    pub id: String,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoalProgress {
    pub year: i32,
    pub target: u32,
    pub beaten_count: u32,
    pub beaten_games: Vec<String>,
    pub percent: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeriodStats {
    pub period: StatsPeriod,
    pub label: String,
    pub year: i32,
    pub total_seconds: u64,
    pub session_count: usize,
    pub unique_games: usize,
    pub active_days: usize,
    pub average_session_seconds: u64,
    pub longest_session: Option<PlaySession>,
    pub buckets: Vec<TimeBucket>,
    pub top_games: Vec<GamePlaytime>,
    pub streaks: StreakSummary,
    pub milestones: Vec<Milestone>,
    pub yearly_goal: Option<GoalProgress>,
    pub peak_bucket_label: Option<String>,
    pub peak_weekday: Option<(String, u64)>,
    pub time_of_day_label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameSessionHistory {
    pub game_key: String,
    pub total_seconds: u64,
    pub session_count: usize,
    pub average_session_seconds: u64,
    pub longest_session_seconds: u64,
    pub first_played: Option<u64>,
    pub last_played: Option<u64>,
    pub recent_sessions: Vec<PlaySession>,
    pub daily_breakdown: Vec<TimeBucket>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoreShare {
    pub name: String,
    pub seconds: u64,
    pub games: usize,
    pub share_pct: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct YearInReview {
    pub year: i32,
    pub total_seconds: u64,
    pub session_count: usize,
    pub unique_games: usize,
    pub active_days: usize,
    pub longest_streak_days: u32,
    pub longest_session: Option<PlaySession>,
    pub top_game: Option<GamePlaytime>,
    pub top_games: Vec<GamePlaytime>,
    pub monthly_buckets: Vec<TimeBucket>,
    pub peak_month: Option<(String, u64)>,
    pub peak_weekday: Option<(String, u64)>,
    pub time_of_day_label: String,
    pub beaten_count: u32,
    pub goal_target: Option<u32>,
    pub milestones: Vec<Milestone>,
    pub store_breakdown: Vec<StoreShare>,
    pub top_genres: Vec<(String, u64)>,
    pub achievements_unlocked: u32,
    pub rare_achievements: u32,
}

pub fn today_utc() -> NaiveDate {
    date_from_unix(crate::util::unix_now())
}

pub fn date_year(date: NaiveDate) -> i32 {
    date.year()
}

pub fn date_from_unix(timestamp: u64) -> NaiveDate {
    DateTime::from_timestamp(timestamp as i64, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .date_naive()
}

pub fn format_duration(seconds: u64) -> String {
    if seconds == 0 {
        return "0m".into();
    }
    if seconds < 60 {
        return "< 1m".into();
    }
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let rem_minutes = minutes % 60;
    if hours == 0 {
        format!("{minutes}m")
    } else if hours < 10 {
        if rem_minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {rem_minutes}m")
        }
    } else {
        let h = seconds as f64 / 3600.;
        if h.fract() < 0.05 || h >= 100. {
            format!("{h:.0}h")
        } else {
            format!("{h:.1}h")
        }
    }
}

pub fn format_hours(seconds: u64) -> String {
    let h = seconds as f64 / 3600.;
    if seconds == 0 {
        "0 h".into()
    } else if seconds < 360 {
        format_duration(seconds)
    } else if h.fract() < 0.05 || h >= 100. {
        format!("{h:.0} h")
    } else {
        format!("{h:.1} h")
    }
}

pub fn format_session_timestamp(started_at: u64, ended_at: u64) -> String {
    let start = DateTime::from_timestamp(started_at as i64, 0).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    let end = DateTime::from_timestamp(ended_at.max(started_at) as i64, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    let month = MONTH_SHORT[start.month0() as usize];
    format!(
        "{month} {} · {:02}:{:02} – {:02}:{:02}",
        start.day(),
        start.hour(),
        start.minute(),
        end.hour(),
        end.minute()
    )
}

pub fn period_bounds(period: StatsPeriod, anchor: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    match period {
        StatsPeriod::Week => {
            let offset = i64::from(anchor.weekday().num_days_from_monday());
            let start = anchor - Duration::days(offset);
            Some((start, start + Duration::days(7)))
        }
        StatsPeriod::Month => {
            let start = NaiveDate::from_ymd_opt(anchor.year(), anchor.month(), 1)?;
            let end = add_months(start, 1);
            Some((start, end))
        }
        StatsPeriod::Year => {
            let start = NaiveDate::from_ymd_opt(anchor.year(), 1, 1)?;
            let end = NaiveDate::from_ymd_opt(anchor.year() + 1, 1, 1)?;
            Some((start, end))
        }
        StatsPeriod::AllTime => None,
    }
}

fn add_months(date: NaiveDate, delta: i32) -> NaiveDate {
    let total = date.year() * 12 + date.month0() as i32 + delta;
    let year = total.div_euclid(12);
    let month = total.rem_euclid(12) as u32 + 1;
    NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(date)
}

fn period_label(period: StatsPeriod, anchor: NaiveDate) -> String {
    match period {
        StatsPeriod::Week => {
            let Some((start, end)) = period_bounds(period, anchor) else {
                return "This week".into();
            };
            let last = end - Duration::days(1);
            let start_m = MONTH_SHORT[start.month0() as usize];
            let end_m = MONTH_SHORT[last.month0() as usize];
            if start.year() != last.year() {
                format!(
                    "{start_m} {}, {} – {end_m} {}, {}",
                    start.day(),
                    start.year(),
                    last.day(),
                    last.year()
                )
            } else if start.month() == last.month() {
                format!("{start_m} {} – {}, {}", start.day(), last.day(), last.year())
            } else {
                format!(
                    "{start_m} {} – {end_m} {}, {}",
                    start.day(),
                    last.day(),
                    last.year()
                )
            }
        }
        StatsPeriod::Month => format!("{} {}", MONTH_FULL[anchor.month0() as usize], anchor.year()),
        StatsPeriod::Year => anchor.year().to_string(),
        StatsPeriod::AllTime => "All time".into(),
    }
}

fn day_unix_bounds(day: NaiveDate) -> (u64, u64) {
    let start = day
        .and_hms_opt(0, 0, 0)
        .expect("valid midnight")
        .and_utc()
        .timestamp()
        .max(0) as u64;
    (start, start + 86_400)
}

pub fn split_session_by_day(session: &PlaySession) -> Vec<(NaiveDate, u64)> {
    if session.duration_seconds == 0 {
        return Vec::new();
    }
    if session.imported {
        if session.started_at == 0 {
            return Vec::new();
        }
        return vec![(date_from_unix(session.started_at), session.duration_seconds)];
    }
    let start = session.started_at;
    let effective_end = session
        .started_at
        .saturating_add(session.duration_seconds);
    let mut slices = Vec::new();
    let mut cursor = start;
    let mut remaining = session.duration_seconds;
    while cursor < effective_end && remaining > 0 {
        let day = date_from_unix(cursor);
        let (_, day_end) = day_unix_bounds(day);
        let chunk = (day_end.min(effective_end)).saturating_sub(cursor).min(remaining);
        if chunk == 0 {
            break;
        }
        slices.push((day, chunk));
        cursor = cursor.saturating_add(chunk);
        remaining = remaining.saturating_sub(chunk);
    }
    slices
}

fn clip_session_to_range(
    session: &PlaySession,
    bounds: Option<(NaiveDate, NaiveDate)>,
) -> Vec<(NaiveDate, u64)> {
    let slices = split_session_by_day(session);
    match bounds {
        None => slices,
        Some((start, end)) => slices
            .into_iter()
            .filter(|(day, _)| *day >= start && *day < end)
            .collect(),
    }
}

pub fn compute_streaks(active_days: &BTreeSet<NaiveDate>, today: NaiveDate) -> StreakSummary {
    if active_days.is_empty() {
        return StreakSummary::default();
    }
    let mut longest_days = 0u32;
    let mut longest_start = None;
    let mut longest_end = None;

    let mut run_start = None;
    let mut prev: Option<NaiveDate> = None;
    let mut run_len = 0u32;

    for &day in active_days {
        if prev.is_some_and(|p| p + Duration::days(1) == day) {
            run_len += 1;
        } else {
            run_start = Some(day);
            run_len = 1;
        }
        if run_len >= longest_days {
            longest_days = run_len;
            longest_start = run_start;
            longest_end = Some(day);
        }
        prev = Some(day);
    }

    let mut current_days = 0u32;
    let mut cursor = if active_days.contains(&today) {
        today
    } else if active_days.contains(&(today - Duration::days(1))) {
        today - Duration::days(1)
    } else {
        return StreakSummary {
            current_days: 0,
            longest_days,
            longest_start,
            longest_end,
        };
    };
    while active_days.contains(&cursor) {
        current_days += 1;
        cursor -= Duration::days(1);
    }

    StreakSummary {
        current_days,
        longest_days,
        longest_start,
        longest_end,
    }
}

pub fn compute_milestones(sessions: &[PlaySession], streaks: &StreakSummary) -> Vec<Milestone> {
    let total_seconds: u64 = sessions.iter().map(|s| s.duration_seconds).sum();
    let total_hours = total_seconds / 3600;
    let unique_games: BTreeSet<&str> = sessions.iter().map(|s| s.game_key.as_str()).collect();
    let recorded_count = sessions.iter().filter(|s| !s.imported).count();
    let longest_session = sessions
        .iter()
        .filter(|s| !s.imported)
        .map(|s| s.duration_seconds)
        .max()
        .unwrap_or(0);

    let mut milestones = Vec::new();
    if recorded_count > 0 {
        milestones.push(Milestone {
            id: "first-session".into(),
            label: "First session".into(),
            detail: format!("{recorded_count} recorded"),
        });
    }
    for &hours in &[10u64, 50, 100, 250, 500, 1000] {
        if total_hours >= hours {
            milestones.push(Milestone {
                id: format!("hours-{hours}"),
                label: format!("{hours}h played"),
                detail: "Total playtime milestone".into(),
            });
        }
    }
    for &streak in &[3u32, 7, 14, 30] {
        if streaks.longest_days >= streak {
            milestones.push(Milestone {
                id: format!("streak-{streak}"),
                label: format!("{streak}-day streak"),
                detail: "Consecutive days played".into(),
            });
        }
    }
    for &games in &[5usize, 10, 25, 50] {
        if unique_games.len() >= games {
            milestones.push(Milestone {
                id: format!("games-{games}"),
                label: format!("{games} games"),
                detail: "Unique titles played".into(),
            });
        }
    }
    if longest_session >= 4 * 3600 {
        milestones.push(Milestone {
            id: "marathon".into(),
            label: "Marathon session".into(),
            detail: format!("Longest {}", format_duration(longest_session)),
        });
    }
    milestones
}

fn time_of_day_persona(hour_totals: &[u64; 24]) -> Option<String> {
    let total: u64 = hour_totals.iter().sum();
    if total == 0 {
        return None;
    }
    let morning: u64 = hour_totals[5..12].iter().sum();
    let afternoon: u64 = hour_totals[12..18].iter().sum();
    let evening: u64 = hour_totals[18..23].iter().sum();
    let night: u64 = hour_totals[23] + hour_totals[0..5].iter().sum::<u64>();
    let label = [
        (night, "Night owl"),
        (evening, "Evening player"),
        (afternoon, "Afternoon regular"),
        (morning, "Early bird"),
    ]
    .into_iter()
    .max_by_key(|(secs, _)| *secs)
    .map(|(_, label)| label)
    .unwrap_or("Evening player");
    Some(label.into())
}

fn resolve_title(
    game_key: &str,
    session_title: &str,
    titles: &HashMap<String, String>,
) -> String {
    if let Some(title) = titles.get(game_key)
        && !title.is_empty()
    {
        return title.clone();
    }
    if !session_title.is_empty() {
        return session_title.to_owned();
    }
    game_key.to_owned()
}

fn build_goal_progress(year: i32, goals: &BTreeMap<i32, YearlyGoal>) -> Option<GoalProgress> {
    let goal = goals.get(&year)?;
    if goal.target == 0 && goal.beaten_games.is_empty() {
        return None;
    }
    let beaten_count = goal.beaten_games.len() as u32;
    let percent = if goal.target > 0 {
        (beaten_count as f32 / goal.target as f32).clamp(0., 1.)
    } else {
        0.
    };
    Some(GoalProgress {
        year,
        target: goal.target,
        beaten_count,
        beaten_games: goal.beaten_games.clone(),
        percent,
    })
}

pub fn available_years(sessions: &[PlaySession], today: NaiveDate) -> Vec<i32> {
    let mut years = BTreeSet::new();
    years.insert(today.year());
    for session in sessions {
        for (day, _) in split_session_by_day(session) {
            years.insert(day.year());
        }
    }
    years.into_iter().rev().collect()
}

pub fn aggregate_period(
    sessions: &[PlaySession],
    period: StatsPeriod,
    anchor: NaiveDate,
    today: NaiveDate,
    goals: &BTreeMap<i32, YearlyGoal>,
    titles: &HashMap<String, String>,
) -> PeriodStats {
    let bounds = period_bounds(period, anchor);
    let year = match period {
        StatsPeriod::AllTime => today.year(),
        _ => anchor.year(),
    };
    let beaten_set: BTreeSet<&str> = goals
        .get(&year)
        .map(|g| g.beaten_games.iter().map(String::as_str).collect())
        .unwrap_or_default();

    let mut total_seconds = 0u64;
    let mut session_count = 0usize;
    let mut timed_seconds = 0u64;
    let mut timed_sessions = 0usize;
    let mut period_days = BTreeSet::new();
    let mut all_days = BTreeSet::new();
    let mut longest_session: Option<PlaySession> = None;
    let mut per_day_seconds: BTreeMap<NaiveDate, u64> = BTreeMap::new();
    let mut per_day_sessions: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    let mut weekday_seconds = [0u64; 7];
    let mut hour_seconds = [0u64; 24];

    struct GameAcc {
        title: String,
        seconds: u64,
        sessions: usize,
        last_played: u64,
    }
    let mut per_game: HashMap<String, GameAcc> = HashMap::new();

    for session in sessions {
        if session.imported && session.started_at == 0 {
            if bounds.is_none() && session.duration_seconds > 0 {
                total_seconds = total_seconds.saturating_add(session.duration_seconds);
                let entry = per_game
                    .entry(session.game_key.clone())
                    .or_insert_with(|| GameAcc {
                        title: resolve_title(&session.game_key, &session.title, titles),
                        seconds: 0,
                        sessions: 0,
                        last_played: 0,
                    });
                entry.seconds = entry.seconds.saturating_add(session.duration_seconds);
            }
            continue;
        }
        for (day, secs) in split_session_by_day(session) {
            if secs > 0 {
                all_days.insert(day);
            }
        }
        let slices = clip_session_to_range(session, bounds);
        if slices.is_empty() {
            continue;
        }
        let clipped_seconds: u64 = slices.iter().map(|(_, s)| *s).sum();
        if clipped_seconds == 0 {
            continue;
        }
        total_seconds = total_seconds.saturating_add(clipped_seconds);
        if !session.imported {
            session_count += 1;
            timed_sessions += 1;
            timed_seconds = timed_seconds.saturating_add(clipped_seconds);
        }

        for (day, secs) in &slices {
            period_days.insert(*day);
            *per_day_seconds.entry(*day).or_default() += *secs;
            weekday_seconds[day.weekday().num_days_from_monday() as usize] += *secs;
        }
        if !session.imported
            && let Some((first_day, _)) = slices.first()
        {
            *per_day_sessions.entry(*first_day).or_default() += 1;
        }
        let start_dt = DateTime::from_timestamp(session.started_at as i64, 0)
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
        hour_seconds[start_dt.hour() as usize] += clipped_seconds;

        let entry = per_game
            .entry(session.game_key.clone())
            .or_insert_with(|| GameAcc {
                title: resolve_title(&session.game_key, &session.title, titles),
                seconds: 0,
                sessions: 0,
                last_played: 0,
            });
        entry.seconds = entry.seconds.saturating_add(clipped_seconds);
        if !session.imported {
            entry.sessions += 1;
        }
        entry.last_played = entry.last_played.max(session.ended_at);

        if !session.imported {
            let is_longer = longest_session
                .as_ref()
                .is_none_or(|best| clipped_seconds > best.duration_seconds);
            if is_longer {
                let mut clipped = session.clone();
                clipped.duration_seconds = clipped_seconds;
                clipped.title = resolve_title(&session.game_key, &session.title, titles);
                longest_session = Some(clipped);
            }
        }
    }

    let mut top_games: Vec<GamePlaytime> = per_game
        .into_iter()
        .map(|(game_key, acc)| {
            let share = if total_seconds > 0 {
                acc.seconds as f32 / total_seconds as f32
            } else {
                0.
            };
            let beaten = beaten_set.contains(game_key.as_str());
            GamePlaytime {
                game_key,
                title: acc.title,
                total_seconds: acc.seconds,
                session_count: acc.sessions,
                share,
                last_played: acc.last_played,
                beaten,
            }
        })
        .collect();
    top_games.sort_by(|a, b| {
        b.total_seconds
            .cmp(&a.total_seconds)
            .then_with(|| b.last_played.cmp(&a.last_played))
            .then_with(|| a.title.cmp(&b.title))
    });

    let buckets = build_buckets(
        period,
        anchor,
        today,
        bounds,
        &per_day_seconds,
        &per_day_sessions,
    );

    let peak_bucket_label = buckets
        .iter()
        .filter(|b| b.seconds > 0)
        .max_by_key(|b| b.seconds)
        .map(|b| format!("{} ({})", b.detail_label, format_duration(b.seconds)));

    let peak_weekday = weekday_seconds
        .iter()
        .enumerate()
        .filter(|&(_, &s)| s > 0)
        .max_by_key(|&(_, &s)| s)
        .map(|(idx, &s)| (WEEKDAY_FULL[idx].to_owned(), s));

    let streaks = compute_streaks(&all_days, today);
    let milestones = compute_milestones(sessions, &streaks);
    let yearly_goal = build_goal_progress(year, goals);

    PeriodStats {
        period,
        label: period_label(period, anchor),
        year,
        total_seconds,
        session_count,
        unique_games: top_games.len(),
        active_days: period_days.len(),
        average_session_seconds: timed_seconds.checked_div(timed_sessions as u64).unwrap_or(0),
        longest_session,
        buckets,
        top_games,
        streaks,
        milestones,
        yearly_goal,
        peak_bucket_label,
        peak_weekday,
        time_of_day_label: time_of_day_persona(&hour_seconds),
    }
}

fn build_buckets(
    period: StatsPeriod,
    anchor: NaiveDate,
    today: NaiveDate,
    bounds: Option<(NaiveDate, NaiveDate)>,
    per_day_seconds: &BTreeMap<NaiveDate, u64>,
    per_day_sessions: &BTreeMap<NaiveDate, usize>,
) -> Vec<TimeBucket> {
    match period {
        StatsPeriod::Week => {
            let Some((start, _)) = bounds else {
                return Vec::new();
            };
            (0..7)
                .map(|offset| {
                    let day = start + Duration::days(offset);
                    TimeBucket {
                        label: WEEKDAY_SHORT[offset as usize].into(),
                        detail_label: format!(
                            "{}, {} {}",
                            WEEKDAY_SHORT[offset as usize],
                            MONTH_SHORT[day.month0() as usize],
                            day.day()
                        ),
                        seconds: per_day_seconds.get(&day).copied().unwrap_or(0),
                        sessions: per_day_sessions.get(&day).copied().unwrap_or(0),
                        is_current: day == today,
                    }
                })
                .collect()
        }
        StatsPeriod::Month => {
            let Some((start, end)) = bounds else {
                return Vec::new();
            };
            let days = (end - start).num_days().max(0) as usize;
            (0..days)
                .map(|offset| {
                    let day = start + Duration::days(offset as i64);
                    let day_num = day.day();
                    let label = if day_num == 1 || day_num % 5 == 0 || offset + 1 == days {
                        day_num.to_string()
                    } else {
                        String::new()
                    };
                    TimeBucket {
                        label,
                        detail_label: format!(
                            "{} {}",
                            MONTH_SHORT[day.month0() as usize],
                            day.day()
                        ),
                        seconds: per_day_seconds.get(&day).copied().unwrap_or(0),
                        sessions: per_day_sessions.get(&day).copied().unwrap_or(0),
                        is_current: day == today,
                    }
                })
                .collect()
        }
        StatsPeriod::Year => {
            let year = anchor.year();
            (0..12)
                .map(|month0| {
                    let month = month0 as u32 + 1;
                    let seconds: u64 = per_day_seconds
                        .iter()
                        .filter(|(d, _)| d.year() == year && d.month() == month)
                        .map(|(_, s)| *s)
                        .sum();
                    let sessions: usize = per_day_sessions
                        .iter()
                        .filter(|(d, _)| d.year() == year && d.month() == month)
                        .map(|(_, c)| *c)
                        .sum();
                    TimeBucket {
                        label: MONTH_SHORT[month0].into(),
                        detail_label: format!("{} {year}", MONTH_FULL[month0]),
                        seconds,
                        sessions,
                        is_current: year == today.year() && month == today.month(),
                    }
                })
                .collect()
        }
        StatsPeriod::AllTime => {
            let first_year = per_day_seconds
                .keys()
                .next()
                .map_or(today.year(), Datelike::year);
            let last_year = per_day_seconds
                .keys()
                .next_back()
                .map_or(today.year(), Datelike::year)
                .max(today.year());
            if first_year == last_year {
                let mut year_buckets = Vec::with_capacity(12);
                for month0 in 0..12 {
                    let month = month0 as u32 + 1;
                    let seconds: u64 = per_day_seconds
                        .iter()
                        .filter(|(d, _)| d.year() == first_year && d.month() == month)
                        .map(|(_, s)| *s)
                        .sum();
                    let sessions: usize = per_day_sessions
                        .iter()
                        .filter(|(d, _)| d.year() == first_year && d.month() == month)
                        .map(|(_, c)| *c)
                        .sum();
                    year_buckets.push(TimeBucket {
                        label: MONTH_SHORT[month0].into(),
                        detail_label: format!("{} {first_year}", MONTH_FULL[month0]),
                        seconds,
                        sessions,
                        is_current: first_year == today.year() && month == today.month(),
                    });
                }
                return year_buckets;
            }
            (first_year..=last_year)
                .map(|year| {
                    let seconds: u64 = per_day_seconds
                        .iter()
                        .filter(|(d, _)| d.year() == year)
                        .map(|(_, s)| *s)
                        .sum();
                    let sessions: usize = per_day_sessions
                        .iter()
                        .filter(|(d, _)| d.year() == year)
                        .map(|(_, c)| *c)
                        .sum();
                    TimeBucket {
                        label: year.to_string(),
                        detail_label: year.to_string(),
                        seconds,
                        sessions,
                        is_current: year == today.year(),
                    }
                })
                .collect()
        }
    }
}

pub fn game_history(
    sessions: &[PlaySession],
    game_key: &str,
    today: NaiveDate,
    recent_limit: usize,
) -> GameSessionHistory {
    let mut matching: Vec<PlaySession> = sessions
        .iter()
        .filter(|s| s.game_key == game_key && s.duration_seconds > 0)
        .cloned()
        .collect();
    matching.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| b.ended_at.cmp(&a.ended_at))
    });

    let total_seconds: u64 = matching.iter().map(|s| s.duration_seconds).sum();
    let session_count = matching.len();
    let longest_session_seconds = matching
        .iter()
        .map(|s| s.duration_seconds)
        .max()
        .unwrap_or(0);
    let first_played = matching.iter().map(|s| s.started_at).min();
    let last_played = matching.iter().map(|s| s.ended_at).max();

    let mut daily_seconds: BTreeMap<NaiveDate, u64> = BTreeMap::new();
    let mut daily_sessions: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for session in &matching {
        let slices = split_session_by_day(session);
        for (day, secs) in &slices {
            *daily_seconds.entry(*day).or_default() += *secs;
        }
        if let Some((day, _)) = slices.first() {
            *daily_sessions.entry(*day).or_default() += 1;
        }
    }

    let start_day = today - Duration::days(13);
    let daily_breakdown = (0..14)
        .map(|offset| {
            let day = start_day + Duration::days(offset);
            let label = if offset == 0 || offset == 6 || offset == 13 {
                format!("{} {}", MONTH_SHORT[day.month0() as usize], day.day())
            } else {
                String::new()
            };
            TimeBucket {
                label,
                detail_label: format!(
                    "{}, {} {}",
                    WEEKDAY_SHORT[day.weekday().num_days_from_monday() as usize],
                    MONTH_SHORT[day.month0() as usize],
                    day.day()
                ),
                seconds: daily_seconds.get(&day).copied().unwrap_or(0),
                sessions: daily_sessions.get(&day).copied().unwrap_or(0),
                is_current: day == today,
            }
        })
        .collect();

    matching.truncate(recent_limit);

    GameSessionHistory {
        game_key: game_key.to_owned(),
        total_seconds,
        session_count,
        average_session_seconds: total_seconds.checked_div(session_count as u64).unwrap_or(0),
        longest_session_seconds,
        first_played,
        last_played,
        recent_sessions: matching,
        daily_breakdown,
    }
}

pub fn year_in_review(
    sessions: &[PlaySession],
    year: i32,
    today: NaiveDate,
    goals: &BTreeMap<i32, YearlyGoal>,
    titles: &HashMap<String, String>,
) -> YearInReview {
    let anchor = NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or(today);
    let stats = aggregate_period(sessions, StatsPeriod::Year, anchor, today, goals, titles);

    let bounds = period_bounds(StatsPeriod::Year, anchor);
    let mut year_days = BTreeSet::new();
    let mut year_sessions = Vec::new();
    for session in sessions {
        let slices = clip_session_to_range(session, bounds);
        if !slices.is_empty() {
            let clipped_seconds: u64 = slices.iter().map(|(_, s)| *s).sum();
            for (day, secs) in slices {
                if secs > 0 {
                    year_days.insert(day);
                }
            }
            let mut copy = session.clone();
            copy.duration_seconds = clipped_seconds;
            year_sessions.push(copy);
        }
    }
    let year_streaks = compute_streaks(&year_days, today);
    let year_milestones = compute_milestones(&year_sessions, &year_streaks);

    let peak_month = stats
        .buckets
        .iter()
        .enumerate()
        .filter(|(_, b)| b.seconds > 0)
        .max_by_key(|(_, b)| b.seconds)
        .map(|(idx, b)| (MONTH_FULL[idx].to_owned(), b.seconds));

    let goal = goals.get(&year);
    let beaten_count = goal.map_or(0, |g| g.beaten_games.len() as u32);
    let goal_target = goal.and_then(|g| (g.target > 0).then_some(g.target));

    let store_breakdown = compute_store_breakdown(&stats.top_games, stats.total_seconds);
    let top_game = stats.top_games.first().cloned();
    let top_games = stats.top_games.into_iter().take(5).collect();

    YearInReview {
        year,
        total_seconds: stats.total_seconds,
        session_count: stats.session_count,
        unique_games: stats.unique_games,
        active_days: stats.active_days,
        longest_streak_days: year_streaks.longest_days,
        longest_session: stats.longest_session,
        top_game,
        top_games,
        monthly_buckets: stats.buckets,
        peak_month,
        peak_weekday: stats.peak_weekday,
        time_of_day_label: stats
            .time_of_day_label
            .unwrap_or_else(|| "Evening player".into()),
        beaten_count,
        goal_target,
        milestones: year_milestones,
        store_breakdown,
        top_genres: Vec::new(),
        achievements_unlocked: 0,
        rare_achievements: 0,
    }
}

pub(crate) fn store_display_name(game_key: &str) -> &'static str {
    let prefix = game_key.split(':').next().unwrap_or("");
    match prefix {
        "steam" => "Steam",
        "epic" | "epic_v2" => "Epic Games",
        "gog" => "GOG",
        "xbox" => "Xbox",
        "ubisoft" => "Ubisoft",
        "ea" => "EA",
        "wargaming" => "Wargaming",
        "emulated" => "Emulators",
        "sideload" => "Custom",
        _ => "Other",
    }
}

fn compute_store_breakdown(games: &[GamePlaytime], total_seconds: u64) -> Vec<StoreShare> {
    if games.is_empty() || total_seconds == 0 {
        return Vec::new();
    }
    let mut by_store: HashMap<&'static str, (u64, usize)> = HashMap::new();
    for game in games {
        if game.total_seconds == 0 {
            continue;
        }
        let entry = by_store.entry(store_display_name(&game.game_key)).or_default();
        entry.0 += game.total_seconds;
        entry.1 += 1;
    }
    let mut shares: Vec<StoreShare> = by_store
        .into_iter()
        .map(|(name, (seconds, count))| StoreShare {
            name: name.to_owned(),
            seconds,
            games: count,
            share_pct: (seconds as f32 / total_seconds as f32) * 100.,
        })
        .collect();
    shares.sort_by(|a, b| b.seconds.cmp(&a.seconds));
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(year: i32, month: u32, day: u32, hour: u32, min: u32) -> u64 {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, min, 0)
            .unwrap()
            .and_utc()
            .timestamp() as u64
    }

    fn session(key: &str, title: &str, start: u64, duration: u64) -> PlaySession {
        PlaySession {
            id: format!("{key}-{start}"),
            game_key: key.into(),
            title: title.into(),
            started_at: start,
            ended_at: start + duration,
            duration_seconds: duration,
            imported: false,
        }
    }

    #[test]
    fn midnight_crossing_session_splits_accurately_across_days() {
        let s = session("steam:1", "Hollow Knight", ts(2026, 12, 8, 23, 30), 7200);
        let slices = split_session_by_day(&s);
        assert_eq!(
            slices,
            vec![
                (NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(), 1800),
                (NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(), 5400),
            ]
        );
    }

    #[test]
    fn aggregate_week_month_year_all_time_and_top_games() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let sessions = vec![
            session("steam:1", "Hades", ts(2026, 12, 8, 20, 0), 3600),
            session("steam:2", "Celeste", ts(2026, 12, 9, 21, 0), 1800),
            session("steam:1", "Hades", ts(2026, 12, 10, 19, 0), 7200),
            session("steam:3", "Balatro", ts(2026, 11, 15, 14, 0), 5400),
            session("steam:2", "Celeste", ts(2025, 6, 10, 10, 0), 3600),
        ];
        let mut goals = BTreeMap::new();
        goals.insert(
            2026,
            YearlyGoal {
                target: 10,
                beaten_games: vec!["steam:1".into()],
            },
        );
        let titles = HashMap::from([("steam:1".into(), "Hades II".into())]);

        let week = aggregate_period(&sessions, StatsPeriod::Week, today, today, &goals, &titles);
        assert_eq!(week.total_seconds, 12_600);
        assert_eq!(week.session_count, 3);
        assert_eq!(week.unique_games, 2);
        assert_eq!(week.active_days, 3);
        assert_eq!(week.buckets.len(), 7);
        assert_eq!(week.top_games[0].game_key, "steam:1");
        assert_eq!(week.top_games[0].title, "Hades II");
        assert!(week.top_games[0].beaten);
        assert_eq!(week.streaks.current_days, 3);
        assert_eq!(week.streaks.longest_days, 3);
        assert_eq!(week.yearly_goal.as_ref().unwrap().beaten_count, 1);
        assert_eq!(week.yearly_goal.as_ref().unwrap().target, 10);

        let month = aggregate_period(&sessions, StatsPeriod::Month, today, today, &goals, &titles);
        assert_eq!(month.total_seconds, 12_600);
        assert_eq!(month.buckets.len(), 31);

        let year = aggregate_period(&sessions, StatsPeriod::Year, today, today, &goals, &titles);
        assert_eq!(year.total_seconds, 18_000);
        assert_eq!(year.unique_games, 3);
        assert_eq!(year.buckets.len(), 12);
        assert_eq!(year.buckets[10].seconds, 5_400);
        assert_eq!(year.buckets[11].seconds, 12_600);

        let all = aggregate_period(&sessions, StatsPeriod::AllTime, today, today, &goals, &titles);
        assert_eq!(all.total_seconds, 21_600);
        assert_eq!(all.buckets.len(), 2);
        assert_eq!(all.buckets[0].label, "2025");
        assert_eq!(all.buckets[1].label, "2026");
    }

    #[test]
    fn streaks_handle_yesterday_continuation_and_gaps() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let days = BTreeSet::from([
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
        ]);
        let summary = compute_streaks(&days, today);
        assert_eq!(summary.current_days, 2);
        assert_eq!(summary.longest_days, 4);
        assert_eq!(
            summary.longest_start,
            Some(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap())
        );
        assert_eq!(
            summary.longest_end,
            Some(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap())
        );
    }

    #[test]
    fn game_history_returns_newest_first_and_14_day_sparkline() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let sessions = vec![
            session("steam:1", "Noita", ts(2026, 12, 1, 12, 0), 1200),
            session("steam:1", "Noita", ts(2026, 12, 10, 18, 0), 3600),
            session("steam:2", "Other", ts(2026, 12, 10, 20, 0), 9999),
        ];
        let history = game_history(&sessions, "steam:1", today, 10);
        assert_eq!(history.total_seconds, 4800);
        assert_eq!(history.session_count, 2);
        assert_eq!(history.longest_session_seconds, 3600);
        assert_eq!(history.average_session_seconds, 2400);
        assert_eq!(history.recent_sessions.len(), 2);
        assert_eq!(history.recent_sessions[0].duration_seconds, 3600);
        assert_eq!(history.daily_breakdown.len(), 14);
        assert_eq!(history.daily_breakdown[13].seconds, 3600);
        assert!(history.daily_breakdown[13].is_current);
    }

    #[test]
    fn year_in_review_computes_summary_and_peak_month() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let sessions = vec![
            session("steam:1", "Elden Ring", ts(2026, 3, 14, 23, 0), 14_400),
            session("steam:1", "Elden Ring", ts(2026, 3, 15, 22, 0), 10_800),
            session("steam:2", "Hades", ts(2026, 7, 4, 15, 0), 3_600),
            session("steam:9", "Old Game", ts(2025, 1, 5, 12, 0), 50_000),
        ];
        let mut goals = BTreeMap::new();
        goals.insert(
            2026,
            YearlyGoal {
                target: 6,
                beaten_games: vec!["steam:1".into(), "steam:2".into()],
            },
        );
        let review = year_in_review(&sessions, 2026, today, &goals, &HashMap::new());
        assert_eq!(review.year, 2026);
        assert_eq!(review.total_seconds, 28_800);
        assert_eq!(review.unique_games, 2);
        assert_eq!(review.top_game.as_ref().unwrap().title, "Elden Ring");
        assert_eq!(review.peak_month, Some(("March".into(), 25_200)));
        assert_eq!(review.beaten_count, 2);
        assert_eq!(review.goal_target, Some(6));
        assert!(review.milestones.iter().any(|m| m.id == "marathon"));
    }

    #[test]
    fn duration_formatting_is_compact_and_readable() {
        assert_eq!(format_duration(0), "0m");
        assert_eq!(format_duration(45), "< 1m");
        assert_eq!(format_duration(1800), "30m");
        assert_eq!(format_duration(3600), "1h");
        assert_eq!(format_duration(5400), "1h 30m");
        assert_eq!(format_duration(37_800), "10.5h");
        assert_eq!(format_hours(7200), "2 h");
        assert_eq!(format_hours(5400), "1.5 h");
    }

    #[test]
    fn new_years_eve_session_clips_across_year_boundaries() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let sessions = vec![session(
            "steam:99",
            "Factorio",
            ts(2025, 12, 31, 23, 0),
            7200,
        )];
        let y2025 = aggregate_period(
            &sessions,
            StatsPeriod::Year,
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            today,
            &BTreeMap::new(),
            &HashMap::new(),
        );
        let y2026 = aggregate_period(
            &sessions,
            StatsPeriod::Year,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            today,
            &BTreeMap::new(),
            &HashMap::new(),
        );
        assert_eq!(y2025.total_seconds, 3600);
        assert_eq!(y2026.total_seconds, 3600);
        assert_eq!(available_years(&sessions, today), vec![2026, 2025]);
    }

    #[test]
    fn period_stepping_and_forward_guards_respect_today() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        assert!(!StatsPeriod::Week.can_step_forward(today, today));
        assert!(StatsPeriod::Week.can_step_forward(StatsPeriod::Week.step(today, -1), today));
        assert!(!StatsPeriod::Month.can_step_forward(today, today));
        assert!(StatsPeriod::Month.can_step_forward(StatsPeriod::Month.step(today, -1), today));
        assert!(!StatsPeriod::Year.can_step_forward(today, today));
        assert!(StatsPeriod::Year.can_step_forward(StatsPeriod::Year.step(today, -1), today));
        assert!(!StatsPeriod::AllTime.can_step_forward(today, today));
    }
}
