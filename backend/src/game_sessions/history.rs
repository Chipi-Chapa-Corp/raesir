use crate::storage;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const SESSION_LOG_VERSION: u32 = 1;
pub const CHECKPOINT_INTERVAL_SECONDS: u64 = 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySession {
    pub id: String,
    pub game_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub started_at: u64,
    pub ended_at: u64,
    pub duration_seconds: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSession {
    pub id: String,
    pub game_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub started_at: u64,
    pub last_checkpoint_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct YearlyGoal {
    pub target: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beaten_games: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLog {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub sessions: Vec<PlaySession>,
    #[serde(default)]
    pub active: Vec<ActiveSession>,
    #[serde(default)]
    pub goals: BTreeMap<i32, YearlyGoal>,
}

fn default_version() -> u32 {
    SESSION_LOG_VERSION
}

impl Default for SessionLog {
    fn default() -> Self {
        Self {
            version: SESSION_LOG_VERSION,
            sessions: Vec::new(),
            active: Vec::new(),
            goals: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionStore {
    path: PathBuf,
    log: SessionLog,
}

impl SessionStore {
    pub fn load(dir: &Path) -> Self {
        let path = storage::sessions_path(dir);
        let log = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<SessionLog>(&bytes).ok())
            .unwrap_or_default();
        let mut store = Self { path, log };
        let _ = store.recover_interrupted();
        store
    }

    pub fn from_log(path: PathBuf, log: SessionLog) -> Self {
        Self { path, log }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sessions(&self) -> &[PlaySession] {
        &self.log.sessions
    }

    pub fn active_sessions(&self) -> &[ActiveSession] {
        &self.log.active
    }

    pub fn goals(&self) -> &BTreeMap<i32, YearlyGoal> {
        &self.log.goals
    }

    pub fn yearly_goal(&self, year: i32) -> Option<&YearlyGoal> {
        self.log.goals.get(&year)
    }

    pub fn all_sessions_including_active(&self, now: u64) -> Vec<PlaySession> {
        let mut all = self.log.sessions.clone();
        for active in &self.log.active {
            let ended_at = now.max(active.last_checkpoint_at).max(active.started_at);
            let duration_seconds = ended_at.saturating_sub(active.started_at);
            if duration_seconds > 0 {
                all.push(PlaySession {
                    id: active.id.clone(),
                    game_key: active.game_key.clone(),
                    title: active.title.clone(),
                    started_at: active.started_at,
                    ended_at,
                    duration_seconds,
                    imported: false,
                });
            }
        }
        all
    }

    pub fn local_playtime_seconds(&self, game_key: &str, now: u64) -> u64 {
        let completed: u64 = self
            .log
            .sessions
            .iter()
            .filter(|s| s.game_key == game_key)
            .map(|s| s.duration_seconds)
            .sum();
        let running: u64 = self
            .log
            .active
            .iter()
            .filter(|s| s.game_key == game_key)
            .map(|s| {
                now.max(s.last_checkpoint_at)
                    .max(s.started_at)
                    .saturating_sub(s.started_at)
            })
            .sum();
        completed.saturating_add(running)
    }

    pub fn start(&mut self, game_key: &str, title: &str, now: u64) -> Result<String, String> {
        if let Some(existing) = self.log.active.iter_mut().find(|a| a.game_key == game_key) {
            if existing.title.is_empty() && !title.is_empty() {
                existing.title = title.to_owned();
            }
            existing.last_checkpoint_at = now.max(existing.last_checkpoint_at);
            let id = existing.id.clone();
            self.save()?;
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.log.active.push(ActiveSession {
            id: id.clone(),
            game_key: game_key.to_owned(),
            title: title.to_owned(),
            started_at: now,
            last_checkpoint_at: now,
        });
        self.save()?;
        Ok(id)
    }

    pub fn checkpoint(&mut self, game_key: &str, now: u64) -> Result<bool, String> {
        let Some(active) = self.log.active.iter_mut().find(|a| a.game_key == game_key) else {
            return Ok(false);
        };
        if now.saturating_sub(active.last_checkpoint_at) < CHECKPOINT_INTERVAL_SECONDS {
            return Ok(false);
        }
        active.last_checkpoint_at = now.max(active.started_at);
        self.save()?;
        Ok(true)
    }

    pub fn checkpoint_all(&mut self, now: u64) -> Result<bool, String> {
        if self.log.active.is_empty() {
            return Ok(false);
        }
        for active in &mut self.log.active {
            active.last_checkpoint_at = now.max(active.last_checkpoint_at).max(active.started_at);
        }
        self.save()?;
        Ok(true)
    }

    pub fn finish(&mut self, game_key: &str, now: u64) -> Result<Option<PlaySession>, String> {
        let Some(index) = self.log.active.iter().position(|a| a.game_key == game_key) else {
            return Ok(None);
        };
        let active = self.log.active.remove(index);
        let ended_at = now.max(active.last_checkpoint_at).max(active.started_at);
        let duration_seconds = ended_at.saturating_sub(active.started_at);
        let completed = (duration_seconds > 0).then(|| PlaySession {
            id: active.id,
            game_key: active.game_key,
            title: active.title,
            started_at: active.started_at,
            ended_at,
            duration_seconds,
            imported: false,
        });
        if let Some(session) = &completed {
            self.log.sessions.push(session.clone());
        }
        self.save()?;
        Ok(completed)
    }

    pub fn recover_interrupted(&mut self) -> Result<usize, String> {
        if self.log.active.is_empty() {
            return Ok(0);
        }
        let pending = std::mem::take(&mut self.log.active);
        let mut recovered = 0;
        for active in pending {
            let ended_at = active.last_checkpoint_at.max(active.started_at);
            let duration_seconds = ended_at.saturating_sub(active.started_at);
            if duration_seconds > 0 {
                self.log.sessions.push(PlaySession {
                    id: active.id,
                    game_key: active.game_key,
                    title: active.title,
                    started_at: active.started_at,
                    ended_at,
                    duration_seconds,
                    imported: false,
                });
                recovered += 1;
            }
        }
        self.save()?;
        Ok(recovered)
    }

    pub fn record_completed(&mut self, session: PlaySession) -> Result<(), String> {
        if session.duration_seconds == 0 {
            return Ok(());
        }
        self.log.sessions.push(session);
        self.save()
    }

    pub fn set_yearly_goal_target(
        &mut self,
        year: i32,
        target: Option<u32>,
    ) -> Result<(), String> {
        match target.filter(|&t| t > 0) {
            Some(target) => {
                self.log.goals.entry(year).or_default().target = target;
            }
            None => {
                if let Some(goal) = self.log.goals.get_mut(&year) {
                    goal.target = 0;
                    if goal.beaten_games.is_empty() {
                        self.log.goals.remove(&year);
                    }
                }
            }
        }
        self.save()
    }

    pub fn toggle_beaten_game(&mut self, year: i32, game_key: &str) -> Result<bool, String> {
        let goal = self.log.goals.entry(year).or_default();
        let beaten = if let Some(pos) = goal.beaten_games.iter().position(|k| k == game_key) {
            goal.beaten_games.remove(pos);
            false
        } else {
            goal.beaten_games.push(game_key.to_owned());
            true
        };
        if goal.target == 0 && goal.beaten_games.is_empty() {
            self.log.goals.remove(&year);
        }
        self.save()?;
        Ok(beaten)
    }

    pub fn is_beaten(&self, year: i32, game_key: &str) -> bool {
        self.log
            .goals
            .get(&year)
            .is_some_and(|goal| goal.beaten_games.iter().any(|k| k == game_key))
    }

    pub fn save(&self) -> Result<(), String> {
        storage::write_json(&self.path, &self.log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_checkpoint_and_finish_persists_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = SessionStore::load(dir.path());

        let id = store.start("steam:42", "Portal 2", 1_000).unwrap();
        assert_eq!(store.active_sessions().len(), 1);
        assert_eq!(store.local_playtime_seconds("steam:42", 1_020), 20);

        assert!(!store.checkpoint("steam:42", 1_015).unwrap());
        assert!(store.checkpoint("steam:42", 1_035).unwrap());
        assert_eq!(store.active_sessions()[0].last_checkpoint_at, 1_035);

        let finished = store.finish("steam:42", 1_600).unwrap().unwrap();
        assert_eq!(finished.id, id);
        assert_eq!(finished.game_key, "steam:42");
        assert_eq!(finished.title, "Portal 2");
        assert_eq!(finished.started_at, 1_000);
        assert_eq!(finished.ended_at, 1_600);
        assert_eq!(finished.duration_seconds, 600);
        assert!(store.active_sessions().is_empty());

        let reloaded = SessionStore::load(dir.path());
        assert_eq!(reloaded.sessions().len(), 1);
        assert_eq!(reloaded.sessions()[0], finished);
    }

    #[test]
    fn interrupted_active_session_recovers_from_last_checkpoint_on_reload() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut store = SessionStore::load(dir.path());
            store.start("steam:7", "Hades", 10_000).unwrap();
            assert!(store.checkpoint("steam:7", 10_180).unwrap());
            store.start("steam:8", "ZeroSec", 10_200).unwrap();
        }

        let reloaded = SessionStore::load(dir.path());
        assert!(reloaded.active_sessions().is_empty());
        assert_eq!(reloaded.sessions().len(), 1);
        let recovered = &reloaded.sessions()[0];
        assert_eq!(recovered.game_key, "steam:7");
        assert_eq!(recovered.started_at, 10_000);
        assert_eq!(recovered.ended_at, 10_180);
        assert_eq!(recovered.duration_seconds, 180);
    }

    #[test]
    fn checkpoint_all_flushes_active_sessions_before_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut store = SessionStore::load(dir.path());
            store.start("epic:abc", "Alan Wake 2", 5_000).unwrap();
            assert!(store.checkpoint_all(5_012).unwrap());
        }

        let reloaded = SessionStore::load(dir.path());
        assert_eq!(reloaded.sessions().len(), 1);
        assert_eq!(reloaded.sessions()[0].duration_seconds, 12);
    }

    #[test]
    fn yearly_goal_and_beaten_games_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = SessionStore::load(dir.path());

        store.set_yearly_goal_target(2026, Some(12)).unwrap();
        assert!(store.toggle_beaten_game(2026, "steam:1").unwrap());
        assert!(store.toggle_beaten_game(2026, "steam:2").unwrap());
        assert!(store.is_beaten(2026, "steam:1"));
        assert!(!store.toggle_beaten_game(2026, "steam:1").unwrap());
        assert!(!store.is_beaten(2026, "steam:1"));

        let reloaded = SessionStore::load(dir.path());
        let goal = reloaded.yearly_goal(2026).unwrap();
        assert_eq!(goal.target, 12);
        assert_eq!(goal.beaten_games, vec!["steam:2"]);

        let mut store = reloaded;
        store.set_yearly_goal_target(2026, None).unwrap();
        assert_eq!(store.yearly_goal(2026).unwrap().target, 0);
        assert!(!store.toggle_beaten_game(2026, "steam:2").unwrap());
        assert!(store.yearly_goal(2026).is_none());
    }
}
