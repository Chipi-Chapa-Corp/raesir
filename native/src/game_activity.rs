use crate::{Launcher, downloads, header, header::spinner_colored, icons::icon};
use gpui::{prelude::*, *};
use raesir_backend::{
    game_sessions::{self, ProcessId},
    model::LibraryGame,
    steam_control::Progress,
};
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const START_TIMEOUT: Duration = Duration::from_secs(90);
const QUIT_TIMEOUT: Duration = Duration::from_secs(15);
const CANCEL_START_TIMEOUT: Duration = Duration::from_secs(20);
const CHECKPOINT_INTERVAL: Duration =
    Duration::from_secs(game_sessions::CHECKPOINT_INTERVAL_SECONDS);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    Shaders {
        appid: u32,
        percent: u8,
        root: PathBuf,
    },
    Starting(Instant),
    CancellingStart(Instant),
    Running(Vec<ProcessId>),
    Quitting(Instant, Vec<ProcessId>),
}

#[derive(Clone)]
pub(crate) struct GameSession {
    pub game: Arc<LibraryGame>,
    pub activity: Activity,
    pub started_at: Instant,
    // Set after dispatch. A failed process lookup or a game that was already
    // running cannot trigger an automatic exit.
    pub started_by_raesir: Option<bool>,
    pub last_checkpoint: Option<Instant>,
    pub session_started_rfc3339: Option<String>,
    pub started_instant: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayButton {
    Shaders(u8),
    Starting,
    Quit,
    Quitting,
}

impl PlayButton {
    pub(crate) fn element_id(self) -> &'static str {
        match self {
            Self::Shaders(_) => "game-shaders",
            Self::Starting => "game-starting",
            Self::Quit => "quit-game",
            Self::Quitting => "game-quitting",
        }
    }

    pub(crate) fn can_quit(self) -> bool {
        matches!(self, Self::Shaders(_) | Self::Starting | Self::Quit)
    }

    pub(crate) fn label(self) -> Cow<'static, str> {
        match self {
            Self::Shaders(0) => Cow::Borrowed("Shaders · Skip"),
            Self::Shaders(pct) => Cow::Owned(format!("Shaders {pct}% · Skip")),
            Self::Starting => Cow::Borrowed("Starting…"),
            Self::Quit => Cow::Borrowed("Quit"),
            Self::Quitting => Cow::Borrowed("Quitting…"),
        }
    }

    pub(crate) fn tooltip(self) -> &'static str {
        match self {
            Self::Shaders(_) => "Processing Vulkan shaders — click to skip",
            Self::Starting => "Click to quit",
            Self::Quit => "Quit game",
            Self::Quitting => "Quitting…",
        }
    }

    pub(crate) fn glyph(self, color: u32) -> AnyElement {
        match self {
            Self::Quit => icon("pause").text_color(rgb(color)).into_any_element(),
            _ => spinner_colored("game-transition", 1.25, color),
        }
    }
}

pub(crate) fn game_action_button(
    id: impl Into<ElementId>,
    play: Option<PlayButton>,
    progress: Option<&Progress>,
    idle_icon: &'static str,
    idle_label: Option<&'static str>,
    tooltip: Option<String>,
) -> Stateful<Div> {
    let glyph = match play {
        Some(button) => button.glyph(0x202020),
        None => icon(progress.map_or(idle_icon, downloads::button_icon))
            .text_color(rgb(0x202020))
            .into_any_element(),
    };
    let label = play
        .filter(|button| *button != PlayButton::Quit || idle_label.is_some())
        .map(|button| button.label().into_owned())
        .or_else(|| progress.map(downloads::button_label))
        .or_else(|| idle_label.map(str::to_owned))
        .filter(|label| !label.is_empty());
    header::item_action(id, true)
        .aria_disabled(play.is_some_and(|button| !button.can_quit()))
        .child(glyph)
        .when_some(label, |d, label| {
            let padding = if idle_label.is_some() { 1. } else { 0.7 };
            let gap = if idle_label.is_some() { 0.45 } else { 0.35 };
            d.w_auto()
                .px(rems(padding))
                .gap(rems(gap))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        })
        .when_some(tooltip, header::button_tooltip)
}

#[derive(Debug, PartialEq, Eq)]
enum Transition {
    Unchanged,
    Update(Activity),
    QuitProcesses(Vec<ProcessId>),
    Clear(Option<&'static str>),
    UpdateWithNotice(Activity, &'static str),
}

fn next_transition(
    activity: &Activity,
    dispatch_done: bool,
    observed: Option<&[ProcessId]>,
    observation_failed: bool,
    now: Instant,
) -> Transition {
    match activity {
        Activity::Shaders { .. } => Transition::Unchanged,
        Activity::Starting(since) => {
            if let Some(processes) = observed {
                Transition::Update(Activity::Running(processes.to_vec()))
            } else if now.saturating_duration_since(*since) >= START_TIMEOUT {
                Transition::Clear(Some(
                    "Could not detect the game starting. Check the game client.",
                ))
            } else {
                Transition::Unchanged
            }
        }
        Activity::CancellingStart(since) => {
            if let Some(processes) = observed {
                Transition::QuitProcesses(processes.to_vec())
            } else if dispatch_done
                && now.saturating_duration_since(*since) >= CANCEL_START_TIMEOUT
            {
                Transition::Clear(None)
            } else {
                Transition::Unchanged
            }
        }
        Activity::Running(_) => {
            if observation_failed {
                Transition::Unchanged
            } else if let Some(processes) = observed {
                let next = Activity::Running(processes.to_vec());
                if &next == activity {
                    Transition::Unchanged
                } else {
                    Transition::Update(next)
                }
            } else {
                Transition::Clear(None)
            }
        }
        Activity::Quitting(since, processes) => {
            if observation_failed {
                if now.saturating_duration_since(*since) >= QUIT_TIMEOUT {
                    Transition::UpdateWithNotice(
                        Activity::Running(processes.clone()),
                        "Could not confirm that the game quit.",
                    )
                } else {
                    Transition::Unchanged
                }
            } else if let Some(running) = observed {
                if now.saturating_duration_since(*since) >= QUIT_TIMEOUT {
                    Transition::UpdateWithNotice(
                        Activity::Running(running.to_vec()),
                        "The game is still running. Check for a quit or save confirmation.",
                    )
                } else {
                    Transition::Unchanged
                }
            } else {
                Transition::Clear(None)
            }
        }
    }
}

impl Launcher {
    pub(crate) fn play_button(&self, key: &str) -> Option<PlayButton> {
        self.game_activity
            .get(key)
            .map(|session| match &session.activity {
                Activity::Shaders { percent, .. } => PlayButton::Shaders(*percent),
                Activity::Starting(_) => PlayButton::Starting,
                Activity::Running(_) => PlayButton::Quit,
                Activity::CancellingStart(_) | Activity::Quitting(_, _) => PlayButton::Quitting,
            })
    }

    pub(crate) fn refresh_game_activity(&mut self, cx: &mut Context<Self>) {
        let active: std::collections::HashSet<String> = self.game_activity.keys().cloned().collect();
        self.backend.sync_comet_sessions(&active);
        if let Some(details) = &self.details {
            details.update(cx, |page, cx| page.update_play_button(self, cx));
        }
        self.sync_replay_runtime(cx);
        cx.notify();
    }

    pub(crate) fn watch_game_activity(&mut self, cx: &mut Context<Self>) {
        if self.game_activity_task.is_some() {
            return;
        }
        let window = self.window;
        self.game_activity_task = Some(cx.spawn(async move |this, cx| {
            let mut exit_after_game = false;
            loop {
                let fast_poll = this
                    .update(cx, |this, _| {
                        this.game_activity
                            .values()
                            .any(|session| matches!(session.activity, Activity::CancellingStart(_)))
                    })
                    .unwrap_or(false);
                cx.background_executor()
                    .timer(millis(if fast_poll { 250 } else { 750 }))
                    .await;
                let Ok(tracked) = this.update(cx, |this, _| {
                    (!this.closing).then(|| {
                        this.game_activity
                            .values()
                            .filter(|session| {
                                session.started_by_raesir.is_some()
                                    || matches!(session.activity, Activity::CancellingStart(_))
                            })
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                }) else {
                    break;
                };
                let Some(tracked) = tracked else { break };
                if tracked.is_empty() {
                    if exit_after_game
                        && window
                            .update(cx, |_, _, app| {
                                this.update(app, |this, cx| {
                                    if !this.game_activity.is_empty()
                                        || !this.backend.exit_with_game()
                                    {
                                        return false;
                                    }
                                    if this.mods_watching {
                                        return true;
                                    }
                                    this.quit(cx);
                                    false
                                })
                                .unwrap_or(false)
                            })
                            .unwrap_or(false)
                    {
                        continue;
                    }
                    break;
                }
                let games: Vec<_> = tracked.iter().map(|session| session.game.clone()).collect();
                let observed = cx
                    .background_executor()
                    .spawn(async move { game_sessions::running(games.iter().map(Arc::as_ref)) })
                    .await;
                let now = Instant::now();
                let Ok(should_exit) = this.update(cx, |this, cx| {
                    let mut changed = false;
                    let mut game_stopped = false;
                    let mut to_quit = Vec::new();
                    let mut to_start = Vec::new();
                    let mut to_checkpoint = Vec::new();
                    let mut to_finish = Vec::new();
                    let mut quick_exits = Vec::new();
                    let mut newly_running = Vec::new();
                    let mut finished_sessions = Vec::new();
                    for previous in tracked {
                        let key = &previous.game.key;
                        let Some(current) = this.game_activity.get_mut(key) else {
                            continue;
                        };
                        if !Arc::ptr_eq(&current.game, &previous.game)
                            || current.activity != previous.activity
                        {
                            continue;
                        }
                        let transition = next_transition(
                            &previous.activity,
                            current.started_by_raesir.is_some(),
                            observed
                                .as_ref()
                                .ok()
                                .and_then(|games| games.get(key))
                                .map(Vec::as_slice),
                            observed.is_err(),
                            now,
                        );
                        let was_starting = matches!(previous.activity, Activity::Starting(_));
                        let was_running = matches!(
                            previous.activity,
                            Activity::Running(_) | Activity::Quitting(..)
                        );
                        match transition {
                            Transition::Unchanged => {
                                if was_running
                                    && current.last_checkpoint.is_none_or(|last| {
                                        now.saturating_duration_since(last) >= CHECKPOINT_INTERVAL
                                    })
                                {
                                    current.last_checkpoint = Some(now);
                                    to_checkpoint.push(key.clone());
                                }
                            }
                            Transition::Update(next) => {
                                let entered_running =
                                    was_starting && matches!(next, Activity::Running(_));
                                if entered_running {
                                    current.session_started_rfc3339 =
                                        Some(raesir_backend::util::rfc3339_now());
                                    current.started_instant = Some(now);
                                    newly_running.push(current.game.clone());
                                }
                                current.activity = next;
                                if entered_running {
                                    current.last_checkpoint = Some(now);
                                    to_start.push((key.clone(), previous.game.title.clone()));
                                } else if was_running
                                    && current.last_checkpoint.is_none_or(|last| {
                                        now.saturating_duration_since(last) >= CHECKPOINT_INTERVAL
                                    })
                                {
                                    current.last_checkpoint = Some(now);
                                    to_checkpoint.push(key.clone());
                                }
                                changed = true;
                            }
                            Transition::QuitProcesses(processes) => {
                                to_quit.push((key.clone(), processes));
                            }
                            Transition::Clear(message) => {
                                let elapsed_ms =
                                    now.saturating_duration_since(previous.started_at).as_millis()
                                        as u64;
                                if previous.started_by_raesir == Some(true)
                                    && matches!(previous.activity, Activity::Running(_))
                                    && elapsed_ms
                                        < raesir_backend::diagnostics::FAST_EXIT_SECS * 1000
                                {
                                    quick_exits.push((previous.game.clone(), elapsed_ms));
                                }
                                game_stopped |=
                                    previous.started_by_raesir == Some(true) && was_running;
                                if was_running {
                                    to_finish.push(key.clone());
                                }
                                if let Some(removed) = this.game_activity.remove(key)
                                    && was_running
                                {
                                    finished_sessions.push(removed);
                                }
                                changed = true;
                                if let Some(message) = message {
                                    this.notice(message.into(), cx);
                                }
                            }
                            Transition::UpdateWithNotice(next, message) => {
                                current.activity = next;
                                if was_running
                                    && current.last_checkpoint.is_none_or(|last| {
                                        now.saturating_duration_since(last) >= CHECKPOINT_INTERVAL
                                    })
                                {
                                    current.last_checkpoint = Some(now);
                                    to_checkpoint.push(key.clone());
                                }
                                changed = true;
                                this.notice(message.into(), cx);
                            }
                        }
                    }
                    if !to_start.is_empty() || !to_checkpoint.is_empty() || !to_finish.is_empty() {
                        let backend = this.backend.clone();
                        let finished_keys = to_finish.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .spawn(async move {
                                    for (key, title) in to_start {
                                        backend.start_play_session(&key, &title);
                                    }
                                    for key in to_checkpoint {
                                        backend.checkpoint_play_session(&key);
                                    }
                                    for key in to_finish {
                                        backend.finish_play_session(&key);
                                    }
                                })
                                .await;
                            if !finished_keys.is_empty() {
                                let _ = this.update(cx, |this, cx| {
                                    if let Some(details) = &this.details {
                                        details.update(cx, |page, cx| {
                                            if finished_keys.iter().any(|k| k == page.game_key()) {
                                                page.refresh_playtime_history(cx);
                                            }
                                        });
                                    }
                                    this.refresh_statistics_if_open(cx);
                                });
                            }
                        })
                        .detach();
                    }
                    for game in newly_running {
                        this.start_periodic_save_backup(game);
                    }
                    for session in finished_sessions {
                        this.on_game_session_ended(session, cx);
                    }
                    for (key, processes) in to_quit {
                        this.dispatch_quit_processes(key, processes, cx);
                        changed = false;
                    }
                    for (game, elapsed_ms) in quick_exits {
                        let backend = this.backend.clone();
                        cx.spawn(async move |this, cx| {
                            let diag = cx
                                .background_executor()
                                .spawn(async move { backend.diagnose_quick_exit(&game, elapsed_ms) })
                                .await;
                            if let Some(report) = diag {
                                this.update(cx, |this, cx| this.show_diagnostic(report, cx))
                                    .ok();
                            }
                        })
                        .detach();
                    }
                    if changed {
                        this.refresh_game_activity(cx);
                    }
                    game_stopped && this.game_activity.is_empty() && this.backend.exit_with_game()
                }) else {
                    break;
                };
                exit_after_game = should_exit;
            }
            let _ = this.update(cx, |this, _| this.game_activity_task = None);
        }));
    }

    pub(crate) fn quit_running_game(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(session) = self.game_activity.get_mut(&key) else {
            return;
        };
        match &session.activity {
            Activity::Shaders { appid, root, .. } => {
                let appid = *appid;
                let root = root.clone();
                if let Some(flag) = self.shader_skips.get(&key) {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                session.activity = Activity::Starting(Instant::now());
                self.refresh_game_activity(cx);
                cx.background_executor()
                    .spawn(async move {
                        let _ = raesir_backend::steam_shader::skip(&root, appid);
                    })
                    .detach();
            }
            Activity::Running(processes) => {
                let processes = processes.clone();
                self.dispatch_quit_processes(key, processes, cx);
            }
            Activity::Starting(_) => {
                let game = session.game.clone();
                session.started_by_raesir = Some(false);
                session.activity = Activity::CancellingStart(Instant::now());
                self.refresh_game_activity(cx);
                self.watch_game_activity(cx);
                cx.spawn(async move |this, cx| {
                    let probe = cx
                        .background_executor()
                        .spawn(async move {
                            game_sessions::running(std::iter::once(game.as_ref()))
                                .ok()
                                .and_then(|mut games| games.remove(&game.key))
                        })
                        .await;
                    if let Some(processes) = probe {
                        let _ = this.update(cx, |this, cx| {
                            if this
                                .game_activity
                                .get(&key)
                                .is_some_and(|s| matches!(s.activity, Activity::CancellingStart(_)))
                            {
                                this.dispatch_quit_processes(key, processes, cx);
                            }
                        });
                    }
                })
                .detach();
            }
            Activity::CancellingStart(_) | Activity::Quitting(_, _) => {}
        }
    }

    fn start_periodic_save_backup(&mut self, game: Arc<LibraryGame>) {
        let settings = self.backend.save_settings();
        let Some(interval) = settings.periodic_interval() else {
            return;
        };
        let key = game.key.clone();
        let backend = self.backend.clone();
        let handle_game = game.clone();
        if let Ok(periodic) =
            raesir_backend::saves::periodic::PeriodicBackups::start(&game.id, interval, move || {
                let current = backend.save_settings();
                let next = current.periodic_interval()?;
                let _ = backend.backup_game_saves(&handle_game, false);
                Some(next)
            })
        {
            self.periodic_saves.insert(key, periodic);
        }
    }

    fn on_game_session_ended(&mut self, session: GameSession, cx: &mut Context<Self>) {
        let periodic = self.periodic_saves.remove(&session.game.key);
        let backend = self.backend.clone();
        let game = session.game.clone();
        let started_at = session.session_started_rfc3339;
        let duration_seconds = session
            .started_instant
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);
        let ended_at = raesir_backend::util::rfc3339_now();
        cx.spawn(async move |this, cx| {
            let notice = cx
                .background_executor()
                .spawn(async move {
                    if let Some(periodic) = periodic {
                        periodic.finish();
                    }
                    if let Some(started) = started_at
                        && duration_seconds > 0
                    {
                        backend.record_game_session(&game, &started, &ended_at, duration_seconds);
                    }
                    let settings = backend.save_settings();
                    if settings.enabled {
                        let outcome = backend.backup_game_saves(&game, true);
                        if let Some(err) = outcome.error {
                            return Some(format!("Save backup failed for {}: {err}", game.title));
                        }
                        if outcome.ran && outcome.total_games > 0 {
                            return Some(format!("Backed up saves for {}", game.title));
                        }
                    }
                    None
                })
                .await;
            if let Some(message) = notice {
                this.update(cx, |this, cx| this.notice(message, cx)).ok();
            }
        })
        .detach();
    }

    fn dispatch_quit_processes(
        &mut self,
        key: String,
        processes: Vec<ProcessId>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.game_activity.get_mut(&key) else {
            return;
        };
        let request = Activity::Quitting(Instant::now(), processes.clone());
        session.activity = request.clone();
        self.refresh_game_activity(cx);
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let game = key.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.quit_game(&game, &processes) })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    if let Some(session) = this.game_activity.get_mut(&key)
                        && session.activity == request
                    {
                        let Activity::Quitting(_, processes) = request else {
                            unreachable!()
                        };
                        session.activity = Activity::Running(processes);
                        this.notice(error, cx);
                        this.refresh_game_activity(cx);
                    }
                });
            }
        })
        .detach();
    }
}

pub(crate) const PASSIVE_POLL_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PassiveTrackerDelta {
    pub started: Vec<(String, String)>,
    pub continued: Vec<String>,
    pub finished: Vec<String>,
}

#[derive(Default)]
pub(crate) struct PassivePlaytimeTracker {
    active: std::collections::HashMap<String, String>,
}

impl PassivePlaytimeTracker {
    pub(crate) fn reconcile(
        &mut self,
        candidates: &[LibraryGame],
        observed: &std::collections::HashMap<String, Vec<ProcessId>>,
    ) -> PassiveTrackerDelta {
        let mut delta = PassiveTrackerDelta::default();
        let mut still_running = std::collections::HashSet::new();

        for game in candidates {
            if observed.get(&game.key).is_some_and(|procs| !procs.is_empty()) {
                still_running.insert(game.key.as_str());
                if self.active.contains_key(&game.key) {
                    delta.continued.push(game.key.clone());
                } else {
                    self.active.insert(game.key.clone(), game.title.clone());
                    delta.started.push((game.key.clone(), game.title.clone()));
                }
            }
        }

        let gone: Vec<String> = self
            .active
            .keys()
            .filter(|key| !still_running.contains(key.as_str()))
            .cloned()
            .collect();
        for key in gone {
            self.active.remove(&key);
            delta.finished.push(key);
        }

        delta
    }
}

pub(crate) fn non_steam_trackable_games(
    report: &raesir_backend::model::Report,
) -> Vec<LibraryGame> {
    let host = raesir_backend::model::Os::host();
    report
        .catalog
        .iter()
        .filter(|game| {
            game.store != "steam"
                && game.installations.iter().any(|install| {
                    install.os == host && matches!(install.state.as_str(), "installed" | "external")
                })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        Activity, CANCEL_START_TIMEOUT, PassivePlaytimeTracker, PlayButton, QUIT_TIMEOUT,
        Transition, next_transition, non_steam_trackable_games,
    };
    use raesir_backend::{
        game_sessions::ProcessId,
        model::{Installation, LibraryGame, Os, Report},
    };
    use std::{
        collections::HashMap,
        time::{Duration, Instant},
    };

    fn pid(id: u32) -> ProcessId {
        serde_json::from_value(serde_json::json!({ "pid": id, "started": 1 })).unwrap()
    }

    fn installed_game(store: &str, id: &str, title: &str, state: &str) -> LibraryGame {
        raesir_backend::catalog::entry(
            store,
            id,
            title,
            vec![Installation {
                library: store.into(),
                path: format!("/games/{id}"),
                os: Os::host(),
                state: state.into(),
                last_seen: 0,
            }],
            store,
        )
    }

    #[test]
    fn passive_tracker_filters_installed_non_steam_games_and_tracks_lifecycle() {
        let report = Report {
            host_os: Os::host(),
            games: Vec::new(),
            libraries: Vec::new(),
            volumes: Vec::new(),
            linux_systems: Vec::new(),
            warnings: Vec::new(),
            owned_account: None,
            owned_source: String::new(),
            epic: Default::default(),
            ea: Default::default(),
            catalog: vec![
                installed_game("steam", "730", "Counter-Strike 2", "installed"),
                installed_game("ea", "bf6", "Battlefield 6", "installed"),
                installed_game("wargaming", "wot", "World of Tanks", "installed"),
                installed_game("xbox", "inc", "Incomplete Game", "incomplete"),
            ],
            scanned_at: 0,
        };
        let candidates = non_steam_trackable_games(&report);
        let keys: Vec<&str> = candidates.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, vec!["ea:bf6", "wargaming:wot"]);

        let mut tracker = PassivePlaytimeTracker::default();
        let mut observed = HashMap::new();
        observed.insert("ea:bf6".into(), vec![pid(101)]);

        let first = tracker.reconcile(&candidates, &observed);
        assert_eq!(first.started, vec![("ea:bf6".into(), "Battlefield 6".into())]);
        assert!(first.continued.is_empty());
        assert!(first.finished.is_empty());

        observed.insert("wargaming:wot".into(), vec![pid(202)]);
        let second = tracker.reconcile(&candidates, &observed);
        assert_eq!(
            second.started,
            vec![("wargaming:wot".into(), "World of Tanks".into())]
        );
        assert_eq!(second.continued, vec!["ea:bf6".to_owned()]);
        assert!(second.finished.is_empty());

        observed.remove("ea:bf6");
        let third = tracker.reconcile(&candidates, &observed);
        assert!(third.started.is_empty());
        assert_eq!(third.continued, vec!["wargaming:wot".to_owned()]);
        assert_eq!(third.finished, vec!["ea:bf6".to_owned()]);

        observed.clear();
        let fourth = tracker.reconcile(&candidates, &observed);
        assert!(fourth.started.is_empty());
        assert!(fourth.continued.is_empty());
        assert_eq!(fourth.finished, vec!["wargaming:wot".to_owned()]);
    }

    #[test]
    fn starting_button_can_quit_immediately() {
        assert!(PlayButton::Shaders(67).can_quit());
        assert_eq!(PlayButton::Shaders(0).label(), "Shaders · Skip");
        assert_eq!(PlayButton::Shaders(67).label(), "Shaders 67% · Skip");
        assert!(PlayButton::Starting.can_quit());
        assert!(PlayButton::Quit.can_quit());
        assert!(!PlayButton::Quitting.can_quit());
        assert_eq!(PlayButton::Quit.label(), "Quit");
    }

    #[test]
    fn cancelling_start_quits_processes_as_soon_as_they_appear() {
        let now = Instant::now();
        let activity = Activity::CancellingStart(now);
        assert_eq!(
            next_transition(&activity, false, None, false, now),
            Transition::Unchanged
        );
        assert_eq!(
            next_transition(&activity, false, Some(&[pid(42)]), false, now),
            Transition::QuitProcesses(vec![pid(42)])
        );
        assert_eq!(
            next_transition(
                &activity,
                false,
                None,
                false,
                now + CANCEL_START_TIMEOUT + Duration::from_secs(1)
            ),
            Transition::Unchanged
        );
        assert_eq!(
            next_transition(
                &activity,
                true,
                None,
                false,
                now + CANCEL_START_TIMEOUT
            ),
            Transition::Clear(None)
        );
    }

    #[test]
    fn quitting_clears_when_gone_and_restores_after_timeout() {
        let now = Instant::now();
        let procs = vec![pid(7)];
        let activity = Activity::Quitting(now, procs.clone());
        assert_eq!(
            next_transition(&activity, true, None, false, now),
            Transition::Clear(None)
        );
        assert_eq!(
            next_transition(&activity, true, Some(&procs), false, now),
            Transition::Unchanged
        );
        assert!(matches!(
            next_transition(&activity, true, Some(&procs), false, now + QUIT_TIMEOUT),
            Transition::UpdateWithNotice(Activity::Running(_), _)
        ));
    }
}
