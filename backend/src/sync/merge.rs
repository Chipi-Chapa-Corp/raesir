use super::format::{
    CustomTierlist, DeviceFile, DeviceInfo, FORMAT, Field, GameState, PlaySession, Playtime,
    Stamp, Stamped, TAG_PREFIX, tag_of,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalGame {
    pub store: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favourite: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tags: BTreeSet<String>,
}

impl PersonalGame {
    pub fn field_value(&self, field: Field) -> Value {
        match field {
            Field::Status => self
                .status
                .as_deref()
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
            Field::Favourite => {
                if self.favourite {
                    Value::Bool(true)
                } else {
                    Value::Null
                }
            }
            Field::Hidden => {
                if self.hidden {
                    Value::Bool(true)
                } else {
                    Value::Null
                }
            }
            Field::Rating => self
                .rating
                .map(|r| Value::from(r))
                .unwrap_or(Value::Null),
            Field::Notes => self
                .notes
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
            Field::Tier => self
                .tier
                .as_deref()
                .filter(|s| matches!(*s, "S" | "A" | "B" | "C" | "D"))
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
        }
    }

    pub fn set_field(&mut self, field: Field, value: &Value) {
        match field {
            Field::Status => {
                self.status = value
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Field::Favourite => {
                self.favourite = value.as_bool().unwrap_or(false);
            }
            Field::Hidden => {
                self.hidden = value.as_bool().unwrap_or(false);
            }
            Field::Rating => {
                self.rating = value
                    .as_u64()
                    .and_then(|v| u8::try_from(v).ok())
                    .filter(|&v| (1..=5).contains(&v));
            }
            Field::Notes => {
                self.notes = value
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Field::Tier => {
                self.tier = value
                    .as_str()
                    .filter(|s| matches!(*s, "S" | "A" | "B" | "C" | "D"))
                    .map(str::to_owned);
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalGameSessions {
    pub store: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub playtime: Playtime,
    #[serde(default)]
    pub sessions: Vec<PlaySession>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalState {
    pub games: BTreeMap<String, LocalGame>,
    pub tierlists: BTreeMap<String, CustomTierlist>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalGame {
    pub personal: PersonalGame,
    pub playtime: Playtime,
    pub sessions: Vec<PlaySession>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncLedger {
    #[serde(default)]
    pub clock: u64,
    #[serde(default)]
    pub games: BTreeMap<String, LedgerGame>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tierlists: BTreeMap<String, Stamped>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerGame {
    #[serde(default)]
    pub store: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub seen: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Stamped>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub imported_sessions: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lowered: Option<Stamp>,
}

impl LedgerGame {
    fn is_empty(&self) -> bool {
        !self.seen
            && self.fields.is_empty()
            && self.imported_sessions.is_empty()
            && self.published_minutes.is_none()
            && self.lowered.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeSummary {
    pub fields_changed: usize,
    pub sessions_added: usize,
    pub playtime_updated: usize,
    pub waiting_games: usize,
}

#[derive(Clone, Debug)]
pub struct MergeOutcome {
    pub updated_local: LocalState,
    pub ledger: SyncLedger,
    pub own_file: DeviceFile,
    pub summary: MergeSummary,
}

pub fn merge(
    local: &LocalState,
    mut ledger: SyncLedger,
    remotes: &[DeviceFile],
    me: &DeviceInfo,
    now: &str,
) -> MergeOutcome {
    stamp_local_changes(local, &mut ledger, me, now);

    let valid_remotes: Vec<&DeviceFile> = remotes
        .iter()
        .filter(|r| r.device.id != me.id && r.format <= FORMAT)
        .collect();

    for remote in &valid_remotes {
        ledger.clock = ledger.clock.max(remote.clock);
    }

    let mut updated_local = local.clone();
    let mut summary = MergeSummary::default();
    let mut waiting = BTreeSet::new();
    let mut remote_playtimes: BTreeMap<&str, Vec<&Playtime>> = BTreeMap::new();

    for remote in &valid_remotes {
        for (id, theirs) in &remote.tierlists {
            if ledger
                .tierlists
                .get(id)
                .is_none_or(|mine| theirs.stamp > mine.stamp)
            {
                ledger.tierlists.insert(id.clone(), theirs.clone());
            }
        }
        for (key, rg) in &remote.games {
            let Some(local_game) = updated_local.games.get_mut(key) else {
                waiting.insert(key.as_str());
                continue;
            };
            let lg = ledger.games.entry(key.clone()).or_default();
            take_fields(lg, rg);
            let new_sessions = take_sessions(lg, local_game, rg);
            if !new_sessions.is_empty() {
                summary.sessions_added += new_sessions.len();
                local_game.sessions.extend(new_sessions);
                local_game
                    .sessions
                    .sort_by(|a, b| a.started_at.cmp(&b.started_at));
            }
            if let Some(p) = &rg.playtime {
                remote_playtimes.entry(key.as_str()).or_default().push(p);
            }
        }
    }
    summary.waiting_games = waiting.len();

    let mut merged_playtimes = BTreeMap::new();
    for (key, local_game) in &mut updated_local.games {
        let lg = ledger.games.entry(key.clone()).or_default();
        for (field_key, stamped) in &lg.fields {
            if let Some(tag) = tag_of(field_key) {
                let on = stamped.value.as_bool() == Some(true);
                if on != local_game.personal.tags.contains(tag) {
                    if on {
                        local_game.personal.tags.insert(tag.to_owned());
                    } else {
                        local_game.personal.tags.remove(tag);
                    }
                    summary.fields_changed += 1;
                }
                continue;
            }
            let Some(field) = Field::parse(field_key) else {
                continue;
            };
            if stamped.value != local_game.personal.field_value(field) {
                local_game.personal.set_field(field, &stamped.value);
                summary.fields_changed += 1;
            }
        }
        let merged = merge_playtime(
            lg,
            &local_game.playtime,
            remote_playtimes
                .get(key.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        if merged.minutes != local_game.playtime.minutes
            || merged.first_played != local_game.playtime.first_played
            || merged.last_played != local_game.playtime.last_played
        {
            local_game.playtime = merged.clone();
            summary.playtime_updated += 1;
        }
        lg.published_minutes = Some(merged.minutes);
        merged_playtimes.insert(key.clone(), merged);
    }

    for (id, stamped) in &ledger.tierlists {
        if stamped.value.is_null() {
            if updated_local.tierlists.remove(id).is_some() {
                summary.fields_changed += 1;
            }
        } else if let Ok(mut list) = serde_json::from_value::<CustomTierlist>(stamped.value.clone()) {
            list.id.clone_from(id);
            if updated_local.tierlists.get(id) != Some(&list) {
                updated_local.tierlists.insert(id.clone(), list);
                summary.fields_changed += 1;
            }
        }
    }

    ledger.games.retain(|_, g| !g.is_empty());
    let own_file = build_own_file(&updated_local, &ledger, &merged_playtimes, me, now);

    MergeOutcome {
        updated_local,
        ledger,
        own_file,
        summary,
    }
}

fn stamp_local_changes(local: &LocalState, ledger: &mut SyncLedger, me: &DeviceInfo, now: &str) {
    let SyncLedger {
        clock,
        games,
        tierlists,
    } = ledger;
    let tierlist_ids: BTreeSet<String> = local
        .tierlists
        .keys()
        .chain(tierlists.keys())
        .cloned()
        .collect();
    for id in tierlist_ids {
        let val = local
            .tierlists
            .get(&id)
            .and_then(|list| serde_json::to_value(list).ok())
            .unwrap_or(Value::Null);
        let stamp = match tierlists.get(&id) {
            Some(prev) if prev.value == val => continue,
            Some(_) => {
                *clock += 1;
                Stamp {
                    clock: *clock,
                    at: now.to_owned(),
                    device: me.id.clone(),
                }
            }
            None if val.is_null() => continue,
            None => {
                *clock += 1;
                Stamp {
                    clock: *clock,
                    at: now.to_owned(),
                    device: me.id.clone(),
                }
            }
        };
        tierlists.insert(id, Stamped { value: val, stamp });
    }
    for (key, game) in &local.games {
        let lg = games.entry(key.clone()).or_default();
        lg.store.clone_from(&game.personal.store);
        lg.id.clone_from(&game.personal.id);
        lg.title.clone_from(&game.personal.title);

        for field in Field::ALL {
            let val = game.personal.field_value(field);
            let stamp = match lg.fields.get(field.key()) {
                Some(prev) if prev.value == val => continue,
                Some(_) => {
                    *clock += 1;
                    Stamp {
                        clock: *clock,
                        at: now.to_owned(),
                        device: me.id.clone(),
                    }
                }
                None if val.is_null() => continue,
                None if lg.seen => {
                    *clock += 1;
                    Stamp {
                        clock: *clock,
                        at: now.to_owned(),
                        device: me.id.clone(),
                    }
                }
                None => Stamp {
                    clock: 0,
                    at: String::new(),
                    device: me.id.clone(),
                },
            };
            lg.fields
                .insert(field.key().to_owned(), Stamped { value: val, stamp });
        }

        let tag_names: BTreeSet<String> = game
            .personal
            .tags
            .iter()
            .cloned()
            .chain(
                lg.fields
                    .keys()
                    .filter_map(|k| tag_of(k))
                    .map(str::to_owned),
            )
            .collect();
        for tag in tag_names {
            let field_key = format!("{TAG_PREFIX}{tag}");
            let val = if game.personal.tags.contains(&tag) {
                Value::Bool(true)
            } else {
                Value::Null
            };
            let stamp = match lg.fields.get(&field_key) {
                Some(prev) if prev.value == val => continue,
                Some(_) => {
                    *clock += 1;
                    Stamp {
                        clock: *clock,
                        at: now.to_owned(),
                        device: me.id.clone(),
                    }
                }
                None if val.is_null() => continue,
                None if lg.seen => {
                    *clock += 1;
                    Stamp {
                        clock: *clock,
                        at: now.to_owned(),
                        device: me.id.clone(),
                    }
                }
                None => Stamp {
                    clock: 0,
                    at: String::new(),
                    device: me.id.clone(),
                },
            };
            lg.fields.insert(field_key, Stamped { value: val, stamp });
        }

        lg.seen = true;

        if lg
            .published_minutes
            .is_some_and(|before| game.playtime.minutes < before)
        {
            *clock += 1;
            lg.lowered = Some(Stamp {
                clock: *clock,
                at: now.to_owned(),
                device: me.id.clone(),
            });
        }
    }
}

fn take_fields(lg: &mut LedgerGame, rg: &GameState) {
    for (key, theirs) in &rg.fields {
        if Field::parse(key).is_none() && tag_of(key).is_none() {
            continue;
        }
        if lg
            .fields
            .get(key)
            .is_none_or(|mine| theirs.stamp > mine.stamp)
        {
            lg.fields.insert(key.clone(), theirs.clone());
        }
    }
}

fn take_sessions(lg: &mut LedgerGame, local_game: &LocalGame, rg: &GameState) -> Vec<PlaySession> {
    let existing: HashSet<&str> = local_game
        .sessions
        .iter()
        .map(|s| s.started_at.as_str())
        .collect();
    let mut added = Vec::new();
    for session in &rg.sessions {
        if session.started_at.is_empty() || existing.contains(session.started_at.as_str()) {
            continue;
        }
        if lg.imported_sessions.insert(session.started_at.clone()) {
            added.push(session.clone());
        }
    }
    added
}

fn merge_playtime(lg: &mut LedgerGame, mine: &Playtime, theirs: &[&Playtime]) -> Playtime {
    let newest_lowered = theirs
        .iter()
        .filter_map(|p| p.lowered.as_ref())
        .chain(lg.lowered.as_ref())
        .max()
        .cloned();
    let minutes = std::iter::once((lg.lowered.as_ref(), mine.minutes))
        .chain(theirs.iter().map(|p| (p.lowered.as_ref(), p.minutes)))
        .filter(|(lowered, _)| *lowered == newest_lowered.as_ref())
        .map(|(_, m)| m)
        .max()
        .unwrap_or(mine.minutes);
    let dates = |pick: fn(&Playtime) -> &Option<String>| {
        std::iter::once(mine)
            .chain(theirs.iter().copied())
            .filter_map(move |p| pick(p).as_deref())
            .filter(|s| !s.is_empty())
    };
    let first_played = dates(|p| &p.first_played)
        .min()
        .map(str::to_owned)
        .or_else(|| mine.first_played.clone());
    let last_played = dates(|p| &p.last_played)
        .max()
        .map(str::to_owned)
        .or_else(|| mine.last_played.clone());
    lg.lowered = newest_lowered.clone();
    Playtime {
        minutes,
        first_played,
        last_played,
        lowered: newest_lowered,
    }
}

fn build_own_file(
    local: &LocalState,
    ledger: &SyncLedger,
    playtimes: &BTreeMap<String, Playtime>,
    me: &DeviceInfo,
    now: &str,
) -> DeviceFile {
    let keys: BTreeSet<&String> = ledger.games.keys().chain(local.games.keys()).collect();
    let mut games = BTreeMap::new();
    for key in keys {
        let g = local.games.get(key);
        let lg = ledger.games.get(key);
        let fields = lg.map(|l| l.fields.clone()).unwrap_or_default();
        let playtime = playtimes
            .get(key)
            .filter(|p| p.minutes > 0 || p.first_played.is_some() || p.lowered.is_some())
            .cloned();
        let imported = lg.map(|l| &l.imported_sessions);
        let own_sessions: Vec<PlaySession> = g
            .map(|game| {
                game.sessions
                    .iter()
                    .filter(|s| imported.is_none_or(|imp| !imp.contains(&s.started_at)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if fields.is_empty() && playtime.is_none() && own_sessions.is_empty() {
            continue;
        }
        let (store, id, title) = match (g, lg) {
            (Some(game), _) => (
                game.personal.store.clone(),
                game.personal.id.clone(),
                game.personal.title.clone(),
            ),
            (None, Some(l)) => (l.store.clone(), l.id.clone(), l.title.clone()),
            (None, None) => continue,
        };
        games.insert(
            key.clone(),
            GameState {
                store,
                id,
                title,
                fields,
                playtime,
                sessions: own_sessions,
            },
        );
    }
    DeviceFile {
        format: FORMAT,
        device: me.clone(),
        written_at: now.to_owned(),
        clock: ledger.clock,
        games,
        tierlists: ledger.tierlists.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: id.into(),
            os: "linux".into(),
            app_version: "0.2.0".into(),
        }
    }

    fn game(key: &str) -> (String, LocalGame) {
        (
            key.into(),
            LocalGame {
                personal: PersonalGame {
                    store: "steam".into(),
                    id: "42".into(),
                    title: "Portal".into(),
                    ..Default::default()
                },
                playtime: Playtime::default(),
                sessions: Vec::new(),
            },
        )
    }

    #[test]
    fn causal_edits_win_despite_clock_skew_and_tags_merge_independently() {
        let mut local_a = LocalState::default();
        let (k, mut ga) = game("steam:42");
        ga.personal.favourite = true;
        ga.personal.tags.insert("cozy".into());
        local_a.games.insert(k.clone(), ga);

        // Device A initial sync -> weak clock 0, then makes an edit -> clock 1.
        let r1 = merge(&local_a, SyncLedger::default(), &[], &device("pc-a"), "2026-12-08T10:00:00Z");
        let mut local_a2 = r1.updated_local;
        local_a2.games.get_mut(&k).unwrap().personal.rating = Some(5);
        let r2 = merge(&local_a2, r1.ledger, &[], &device("pc-a"), "2026-12-08T15:00:00Z");
        assert_eq!(r2.own_file.clock, 1);

        // Device B has a clock 5 hours behind, pulls A's state, then changes rating to 4 and adds tag "deck".
        let mut local_b = LocalState::default();
        local_b.games.insert(k.clone(), game("steam:42").1);
        let b1 = merge(
            &local_b,
            SyncLedger::default(),
            std::slice::from_ref(&r2.own_file),
            &device("pc-b"),
            "2026-12-08T10:01:00Z",
        );
        assert!(b1.updated_local.games[&k].personal.favourite);
        assert_eq!(b1.updated_local.games[&k].personal.rating, Some(5));
        assert!(b1.updated_local.games[&k].personal.tags.contains("cozy"));

        let mut local_b2 = b1.updated_local;
        local_b2.games.get_mut(&k).unwrap().personal.rating = Some(4);
        local_b2.games.get_mut(&k).unwrap().personal.tags.insert("deck".into());
        let b2 = merge(
            &local_b2,
            b1.ledger,
            std::slice::from_ref(&r2.own_file),
            &device("pc-b"),
            "2026-12-08T10:02:00Z",
        );
        // Two causal edits on B after seeing A's clock=1 advance Lamport clock to 3.
        assert_eq!(b2.own_file.clock, 3);

        // Device A merges B's newer causal clock (2 > 1) despite B's earlier wall time.
        let a3 = merge(
            &local_a2,
            r2.ledger,
            std::slice::from_ref(&b2.own_file),
            &device("pc-a"),
            "2026-12-08T16:00:00Z",
        );
        assert_eq!(a3.updated_local.games[&k].personal.rating, Some(4));
        assert!(a3.updated_local.games[&k].personal.tags.contains("cozy"));
        assert!(a3.updated_local.games[&k].personal.tags.contains("deck"));
    }

    #[test]
    fn sessions_union_without_resurrection_and_playtime_respects_manual_lowering() {
        let (k, mut ga) = game("steam:42");
        ga.sessions.push(PlaySession {
            started_at: "2026-12-01T10:00:00Z".into(),
            ended_at: Some("2026-12-01T11:00:00Z".into()),
            duration_seconds: 3600,
        });
        ga.playtime = Playtime {
            minutes: 120,
            first_played: Some("2026-12-01T10:00:00Z".into()),
            last_played: Some("2026-12-01T11:00:00Z".into()),
            lowered: None,
        };
        let mut local_a = LocalState::default();
        local_a.games.insert(k.clone(), ga);
        let a1 = merge(&local_a, SyncLedger::default(), &[], &device("a"), "2026-12-08T10:00:00Z");

        let (_, mut gb) = game("steam:42");
        gb.sessions.push(PlaySession {
            started_at: "2026-12-02T10:00:00Z".into(),
            ended_at: Some("2026-12-02T10:30:00Z".into()),
            duration_seconds: 1800,
        });
        gb.playtime = Playtime {
            minutes: 90,
            first_played: Some("2026-12-02T10:00:00Z".into()),
            last_played: Some("2026-12-02T10:30:00Z".into()),
            lowered: None,
        };
        let mut local_b = LocalState::default();
        local_b.games.insert(k.clone(), gb);

        let b1 = merge(
            &local_b,
            SyncLedger::default(),
            std::slice::from_ref(&a1.own_file),
            &device("b"),
            "2026-12-08T10:05:00Z",
        );
        assert_eq!(b1.updated_local.games[&k].sessions.len(), 2);
        assert_eq!(b1.updated_local.games[&k].playtime.minutes, 120);
        assert_eq!(
            b1.updated_local.games[&k].playtime.first_played.as_deref(),
            Some("2026-12-01T10:00:00Z")
        );
        assert_eq!(
            b1.updated_local.games[&k].playtime.last_played.as_deref(),
            Some("2026-12-02T10:30:00Z")
        );
        // Device B's own file only publishes its own session, not the imported one from A.
        assert_eq!(b1.own_file.games[&k].sessions.len(), 1);
        assert_eq!(b1.own_file.games[&k].sessions[0].started_at, "2026-12-02T10:00:00Z");

        // Deleting A's imported session on B should NOT resurrect it on next sync.
        let mut local_b2 = b1.updated_local;
        local_b2
            .games
            .get_mut(&k)
            .unwrap()
            .sessions
            .retain(|s| s.started_at != "2026-12-01T10:00:00Z");
        // Lowering playtime by hand propagates via `lowered` stamp.
        local_b2.games.get_mut(&k).unwrap().playtime.minutes = 45;
        let b2 = merge(
            &local_b2,
            b1.ledger,
            std::slice::from_ref(&a1.own_file),
            &device("b"),
            "2026-12-08T10:10:00Z",
        );
        assert_eq!(b2.updated_local.games[&k].sessions.len(), 1);
        assert_eq!(b2.updated_local.games[&k].playtime.minutes, 45);
        assert!(b2.own_file.games[&k].playtime.as_ref().unwrap().lowered.is_some());

        // Device A accepts B's explicit lowering!
        let a2 = merge(
            &a1.updated_local,
            a1.ledger,
            std::slice::from_ref(&b2.own_file),
            &device("a"),
            "2026-12-08T10:15:00Z",
        );
        assert_eq!(a2.updated_local.games[&k].playtime.minutes, 45);
    }

    #[test]
    fn games_missing_locally_are_counted_as_waiting_without_dropping() {
        let mut local_a = LocalState::default();
        let (k, mut ga) = game("steam:999");
        ga.personal.favourite = true;
        local_a.games.insert(k, ga);
        let a1 = merge(&local_a, SyncLedger::default(), &[], &device("a"), "2026-12-08T10:00:00Z");

        let b1 = merge(
            &LocalState::default(),
            SyncLedger::default(),
            std::slice::from_ref(&a1.own_file),
            &device("b"),
            "2026-12-08T10:05:00Z",
        );
        assert_eq!(b1.summary.waiting_games, 1);
        assert!(b1.updated_local.games.is_empty());
    }

    #[test]
    fn custom_tierlists_sync_and_propagate_deletions() {
        let mut local_a = LocalState::default();
        let mut list = CustomTierlist {
            id: "coop".into(),
            name: "Co-op".into(),
            played_only: false,
            created_at: 100,
            entries: BTreeMap::from([("steam:42".into(), "S".into())]),
        };
        local_a.tierlists.insert(list.id.clone(), list.clone());

        let a1 = merge(&local_a, SyncLedger::default(), &[], &device("a"), "2026-12-08T10:00:00Z");
        let b1 = merge(
            &LocalState::default(),
            SyncLedger::default(),
            std::slice::from_ref(&a1.own_file),
            &device("b"),
            "2026-12-08T10:01:00Z",
        );
        assert_eq!(b1.updated_local.tierlists.get("coop"), Some(&list));

        let mut local_b2 = b1.updated_local;
        list.name = "Best Co-op".into();
        list.entries.insert("steam:99".into(), "A".into());
        local_b2.tierlists.insert("coop".into(), list.clone());
        let b2 = merge(
            &local_b2,
            b1.ledger,
            std::slice::from_ref(&a1.own_file),
            &device("b"),
            "2026-12-08T10:02:00Z",
        );

        let a2 = merge(
            &a1.updated_local,
            a1.ledger,
            std::slice::from_ref(&b2.own_file),
            &device("a"),
            "2026-12-08T10:03:00Z",
        );
        assert_eq!(a2.updated_local.tierlists.get("coop"), Some(&list));

        let mut local_a3 = a2.updated_local;
        local_a3.tierlists.remove("coop");
        let a3 = merge(
            &local_a3,
            a2.ledger,
            std::slice::from_ref(&b2.own_file),
            &device("a"),
            "2026-12-08T10:04:00Z",
        );
        let b3 = merge(
            &b2.updated_local,
            b2.ledger,
            std::slice::from_ref(&a3.own_file),
            &device("b"),
            "2026-12-08T10:05:00Z",
        );
        assert!(b3.updated_local.tierlists.is_empty());
    }
}
