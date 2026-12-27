use crate::{
    Launcher, UninstallTarget, backend::PartitionChoice,
    library::{FerestreSetup, Game},
};
use gpui::*;
use raesir_backend::{model::Report, steam_control::Operation};
use std::{collections::HashMap, sync::Arc};

impl Launcher {
    pub fn start(&mut self, cx: &mut Context<Self>) {
        crate::compatibility::load_cached(self, cx);
        self.start_proton_auto_updates(cx);
        self.sync_overlay_watcher(cx);
        self.refresh_uri_handlers_status(cx);
        self.watch_uri_inbox(cx);
        let backend = self.backend.clone();
        let startup_backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let startup_notice = cx
                .background_executor()
                .spawn(async move {
                    let _ = startup_backend.run_scheduled_backup_if_due();
                    match startup_backend.resume_interrupted_move() {
                        Some(Ok((title, _))) => Some((format!("Finished moving {title}."), true)),
                        Some(Err(err)) => Some((err, false)),
                        None => None,
                    }
                })
                .await;
            if let Some((message, rescan)) = startup_notice {
                this.update(cx, |this, cx| {
                    this.notice(message, cx);
                    if rescan {
                        this.start_refresh(false, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let cached = cx
                .background_executor()
                .spawn(async move { backend.cached() })
                .await;
            this.update(cx, |this, cx| {
                if let Ok(Some(report)) = cached {
                    this.apply_report(report, cx);
                }
                this.start_refresh(false, cx);
            })
            .ok();
        }));
    }

    pub(crate) fn apply_report(&mut self, report: Arc<Report>, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        // A slower refresh callback can arrive after the Xbox import has
        // published a newer inventory. Render the backend's current snapshot.
        let report = self.backend.latest_report().unwrap_or(report);
        let visible_stores = self.backend.visible_stores();
        if self
            .store
            .is_some_and(|i| visible_stores.len() <= 1 || !visible_stores.contains(&i))
        {
            self.store = None;
        }
        let top = self.rows.logical_scroll_top();
        let anchor = self
            .visible
            .get(top.item_ix.saturating_sub(1) * self.columns)
            .and_then(|i| self.games.get(*i))
            .map(|g| g.source.key.clone());
        let old: HashMap<_, _> = std::mem::take(&mut self.games)
            .into_iter()
            .map(|g| (g.source.key.clone(), g))
            .collect();
        self.host = report.host_os;
        self.games = report
            .catalog
            .iter()
            .cloned()
            .filter_map(Game::new)
            .map(|mut game| {
                if let Some(previous) = old.get(&game.source.key) {
                    if previous.source.cover == game.source.cover {
                        game.poster = previous.poster.clone();
                        game.card_poster = previous.card_poster.clone();
                    }
                    if game.title == game.source.id && previous.title != previous.source.id {
                        game.set_title(previous.title.clone());
                    }
                }
                game
            })
            .collect();
        let missing = |key: &str| {
            !self.games.iter().any(|game| game.source.key == key)
                && !self.store_games.iter().any(|game| game.source.key == key)
        };
        if self
            .details
            .as_ref()
            .is_some_and(|page| missing(&page.read(cx).game().key))
        {
            self.details = None;
        }
        if self
            .mods
            .as_ref()
            .is_some_and(|page| missing(&page.read(cx).game().key))
        {
            self.mods = None;
        }
        if matches!(
            &self.confirm,
            Some(UninstallTarget::Game(key) | UninstallTarget::RemoveSideload(key)) if missing(key)
        ) {
            self.confirm = None;
        }
        if self
            .game_settings
            .as_ref()
            .is_some_and(|state| missing(&state.game_key))
        {
            self.game_settings = None;
        }
        self.steam_claim_available = self.backend.steam_claim_available();
        self.epic_v2_checkout_available = self.backend.epic_v2_checkout_available();
        for entry in &mut self.store_games {
            if let Some(updated) = crate::details::find_library_match(&self.games, &entry.source) {
                entry.source = crate::details::merge_store_game(&entry.source, updated);
            }
        }
        for listing in self.store_listings.values_mut() {
            if let Some(updated) =
                crate::details::find_library_match(&self.games, &listing.primary)
            {
                listing.primary = crate::details::merge_store_game(&listing.primary, updated);
            }
            for offer in &mut listing.offers {
                if let Some(updated) =
                    crate::details::find_library_match(&self.games, &offer.game)
                {
                    offer.game = crate::details::merge_store_game(&offer.game, updated);
                    offer.owned_on_store = offer.game.in_library && !offer.game.game_pass_only;
                } else if offer.owned_on_store {
                    offer.owned_on_store = false;
                    offer.game.in_library = false;
                    offer.game.install = None;
                    offer.game.launch = None;
                    offer.game.uninstall = None;
                    offer.game.installations.clear();
                }
            }
        }
        if let Some(page) = &self.details {
            let steam_claim = self.steam_claim_available;
            let epic_checkout = self.epic_v2_checkout_available;
            let games = &self.games;
            page.update(cx, |page, cx| {
                page.sync_store_capabilities(steam_claim, epic_checkout, cx);
                page.sync_from_games(games, cx);
            });
        }
        self.report = Some(report);
        self.shell.borrow().refresh_tray_games();
        self.drain_uri_inbox(cx);
        self.start_mod_updates(cx);
        self.start_game_updates(cx);
        self.set_download_progress(self.backend.current_download_progress(), cx);
        self.watch_downloads(cx);
        self.starting = false;
        self.load_error = None;
        if let Some((key, _)) = &self.game_menu
            && !self.games.iter().any(|g| g.source.key == *key)
        {
            self.game_menu = None;
        }
        let unchanged_covers: std::collections::HashSet<&str> = self
            .games
            .iter()
            .filter(|game| {
                old.get(&game.source.key)
                    .is_some_and(|previous| previous.source.cover == game.source.cover)
            })
            .map(|game| game.source.key.as_str())
            .collect();
        self.artwork_attempted
            .retain(|key| unchanged_covers.contains(key.as_str()));
        if !self.show_drive_filter() && self.os != 0 {
            self.os = 0;
            if let Some(previous) = self.previous_status.take() {
                self.status = previous;
            }
        }
        self.filter(cx);
        if top.item_ix > 0
            && let Some(anchor) = anchor
            && let Some(index) = self
                .visible
                .iter()
                .position(|i| self.games[*i].source.key == anchor)
        {
            self.rows.scroll_to(ListOffset {
                item_ix: 1 + index / self.columns,
                offset_in_item: top.offset_in_item,
            });
            self.wheel_needs_sync = true;
        }
        if let Some(key) = self.pending_launch.clone()
            && self.games.iter().any(|g| g.source.key == key)
        {
            self.pending_launch = None;
            self.action(key, "launch", cx);
        }
    }

    pub fn sync(&mut self, cx: &mut Context<Self>) {
        self.start_refresh(true, cx);
        self.check_game_updates(true, cx);
    }

    pub fn support_project(&mut self, project: &'static str, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.support(project) })
                .await;
            if let Err(error) = result {
                this.update(cx, |this, cx| this.notice(error, cx)).ok();
            }
        })
        .detach();
    }

    pub(crate) fn refresh_store_search_if_active(&mut self, cx: &mut Context<Self>) {
        self.store_search_key = None;
        if self.in_store_mode() {
            self.trigger_store_search(0, cx);
        }
    }

    pub fn configure_ferestre(
        &mut self,
        setup: crate::library::FerestreSetup,
        cx: &mut Context<Self>,
    ) {
        self.start_ferestre_setup(setup, None, cx);
    }

    pub(crate) fn retry_ferestre_sign_in(
        &mut self,
        key: String,
        operation: Operation,
        cx: &mut Context<Self>,
    ) {
        self.start_ferestre_setup(
            FerestreSetup::SignIn,
            Some((key, operation)),
            cx,
        );
    }

    fn start_ferestre_setup(
        &mut self,
        setup: crate::library::FerestreSetup,
        retry: Option<(String, Operation)>,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.ferestre_task.is_some() {
            return;
        }
        if (setup.changes_cli()
            || matches!(setup, FerestreSetup::Runtime | FerestreSetup::MaintainRuntime))
            && self.xbox_game_busy()
        {
            if setup != FerestreSetup::UpdateCli {
                self.notice(
                    "Quit your Xbox games before changing Xbox support.".into(),
                    cx,
                );
            }
            return;
        }
        if setup.changes_cli() {
            self.ferestre_cli_checked = Some(std::time::Instant::now());
        }
        let backend = self.backend.clone();
        self.ferestre_task = Some((
            setup,
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let (report, result) = backend.configure_ferestre(setup)?;
                        let result = result.and_then(|completed| match (completed, retry) {
                            (true, Some((key, Operation::Update))) => {
                                backend.control_download(&key, true)
                            }
                            (true, Some((key, Operation::Install))) => {
                                backend.action(&key, "install").map(|_| ())
                            }
                            _ => Ok(()),
                        });
                        Ok::<_, String>((report, result))
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.ferestre_task = None;
                    match result {
                        Ok((report, result)) => {
                            if let Some(report) = report {
                                this.apply_report(report, cx);
                                this.refresh_store_search_if_active(cx);
                            }
                            if setup == FerestreSetup::SignOut && matches!(result, Ok(())) {
                                this.notice("Signed out of Xbox.".into(), cx);
                            } else if setup != FerestreSetup::UpdateCli
                                && let Err(error) = result
                            {
                                this.notice(error, cx);
                            }
                        }
                        Err(error) if setup != FerestreSetup::UpdateCli => this.notice(error, cx),
                        Err(_) => {}
                    }
                    cx.notify();
                })
                .ok();
            }),
        ));
        cx.notify();
    }

    fn xbox_game_busy(&self) -> bool {
        self.pending_action
            .as_ref()
            .is_some_and(|key| key.starts_with("xbox:"))
            || self.game_activity.keys().any(|key| key.starts_with("xbox:"))
    }

    pub(crate) fn xbox_cli_changing(&self) -> bool {
        self.ferestre_task
            .as_ref()
            .is_some_and(|(setup, _)| setup.changes_cli())
    }

    fn check_ferestre_cli(&mut self, cx: &mut Context<Self>) {
        if self.ferestre_task.is_some()
            || self.confirm.is_some()
            || self.xbox_game_busy()
            || self
                .ferestre_cli_checked
                .is_some_and(|last| last.elapsed().as_secs() < 3600)
            || !self.report.as_ref().is_some_and(|report| {
                report.linux_systems.iter()
                    .any(|system| system.root == "/" && system.managed_ferestre)
            })
            || self.download_operations.iter().any(|(key, progress)| {
                (key.starts_with("xbox:") || key == raesir_backend::ferestre::RUNTIME_JOB)
                    && progress.active()
            })
        {
            return;
        }
        self.configure_ferestre(FerestreSetup::UpdateCli, cx);
    }

    pub fn refresh_on_focus(&mut self, cx: &mut Context<Self>) {
        if self.last_refresh.elapsed().as_secs() > 90 {
            self.start_refresh(false, cx);
        }
    }

    pub(crate) fn start_refresh(&mut self, full: bool, cx: &mut Context<Self>) {
        if self.syncing || self.closing {
            return;
        }
        self.syncing = true;
        let backend = self.backend.clone();
        self.sync_task = Some(cx.spawn(async move |this, cx| {
            let scan = backend.clone();
            let (result, mut error) = cx
                .background_executor()
                .spawn(async move {
                    let error = if full {
                        scan.refresh_ferestre().err()
                    } else {
                        None
                    };
                    (scan.scan(), error)
                })
                .await;
            match result {
                Ok(report) => {
                    if this
                        .update(cx, |this, cx| this.apply_report(report, cx))
                        .is_err()
                    {
                        return;
                    }
                    let pass = backend.clone();
                    let owned = backend.clone();
                    let pass_task = cx
                        .background_executor()
                        .spawn(async move { pass.refresh_game_pass(full) });
                    let owned_task = cx
                        .background_executor()
                        .spawn(async move { owned.ownership() });
                    let (pass_result, owned_result) = futures::join!(pass_task, owned_task);
                    let mut latest = None;
                    match pass_result {
                        Ok(Some(report)) => latest = Some(report),
                        Err(e) => {
                            this.update(cx, |this, cx| this.notice(e, cx)).ok();
                        }
                        _ => {}
                    }
                    match owned_result {
                        Ok(Some(report)) => latest = Some(report),
                        Err(e) if full => error = Some(e),
                        _ => {}
                    }
                    if let Some(report) = latest {
                        this.update(cx, |this, cx| this.apply_report(report, cx))
                            .ok();
                    }
                    if full {
                        for profile in backend.epic_profiles() {
                            let epic = backend.clone();
                            match cx
                                .background_executor()
                                .spawn(async move { epic.refresh_epic(&profile) })
                                .await
                            {
                                Ok(report) => {
                                    this.update(cx, |this, cx| this.apply_report(report, cx))
                                        .ok();
                                }
                                Err(e) => error = Some(e),
                            }
                        }
                    }
                }
                Err(e) => error = Some(e),
            }
            this.update(cx, |this, cx| {
                this.syncing = false;
                this.starting = false;
                this.last_refresh = std::time::Instant::now();
                if this.closing {
                    return;
                }
                if let Some(error) = error {
                    if this.report.is_none() {
                        this.load_error = Some(error.clone());
                    }
                    this.notice(error, cx);
                } else if full {
                    this.notice("Library refreshed".into(), cx);
                }
                this.reset_rows_if_empty();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn reset_rows_if_empty(&mut self) {
        if self.games.is_empty() {
            self.reset_rows();
        }
    }

    pub fn mount(&mut self, id: String, cx: &mut Context<Self>) {
        if self.syncing || self.closing {
            return;
        }
        self.syncing = true;
        let remember = self.remember_partition(&id);
        let backend = self.backend.clone();
        self.sync_task = Some(cx.spawn(async move |this, cx| {
            let partition = id.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.mount(&partition, remember) })
                .await;
            this.update(cx, |this, cx| {
                this.syncing = false;
                match result {
                    Ok(report) => {
                        this.remember_partitions.remove(&id);
                        this.apply_report(report, cx);
                    }
                    Err(e) => this.notice(e, cx),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn remember_partition(&self, id: &str) -> bool {
        self.remember_partitions
            .get(id)
            .copied()
            .unwrap_or_else(|| {
                self.backend.partition_choices().get(id) == Some(&PartitionChoice::Mount)
            })
    }

    pub fn ignore_partition(&mut self, id: String, cx: &mut Context<Self>) {
        if self.closing || (self.host == raesir_backend::model::Os::Linux && self.syncing) {
            return;
        }
        let remember = self.remember_partition(&id);
        self.remember_partitions.remove(&id);
        if self
            .backend
            .set_partition_choice(&id, remember.then_some(PartitionChoice::Ignore))
        {
            let backend = self.backend.clone();
            cx.background_executor()
                .spawn(async move { backend.save_ui() })
                .detach();
        }
        self.ignored_partitions.insert(id);
        cx.notify();
    }

    pub fn action(&mut self, key: String, kind: &'static str, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if kind == "game-settings" {
            self.game_menu = None;
            if let Some(game) = self.games.iter().find(|g| g.source.key == key) {
                let source = Arc::new(game.source.clone());
                self.open_replay_game_settings(source, cx);
            }
            return;
        }
        if kind == "quit" {
            self.game_menu = None;
            self.quit_running_game(key, cx);
            return;
        }
        if kind == "shortcut" {
            self.game_menu = None;
            self.create_shortcut(key, cx);
            return;
        }
        if kind == "launch_settings" {
            self.game_menu = None;
            self.open_launch_settings(key, cx);
            return;
        }
        if kind == "saves" {
            self.open_game_saves(&key, cx);
            return;
        }
        if kind == "move" {
            self.game_menu = None;
            self.choose_move_destination(key, cx);
            return;
        }
        if kind == "verify" {
            self.game_menu = None;
            self.start_verify_game(key, cx);
            return;
        }
        if self.pending_action.is_some() {
            return;
        }
        if matches!(kind, "launch" | "launch-modded" | "install" | "uninstall")
            && self.download_operations.get(&key).is_some_and(|p| {
                (if kind == "uninstall" {
                    p.active()
                } else {
                    p.blocks_play()
                }) && !(kind == "install"
                    && p.phase == raesir_backend::steam_control::Phase::Available)
            })
        {
            return;
        }
        self.game_menu = None;
        if kind == "remove" {
            self.confirm = Some(UninstallTarget::RemoveSideload(key));
            cx.notify();
            return;
        }
        if kind == "uninstall" {
            self.confirm = Some(UninstallTarget::Game(key));
            cx.notify();
            return;
        }
        self.dispatch(key, kind, cx);
    }

    pub fn dispatch(&mut self, key: String, kind: &'static str, cx: &mut Context<Self>) {
        if self.closing || self.pending_action.is_some() {
            return;
        }
        if key.starts_with("xbox:") && self.xbox_cli_changing() {
            self.notice("Wait for Xbox CLI maintenance to finish.".into(), cx);
            return;
        }
        let launching = matches!(kind, "launch" | "launch-modded");
        if (launching || kind == "uninstall") && self.game_activity.contains_key(&key) {
            return;
        }
        let launch_game = if launching {
            let Some(game) = self.games.iter().find(|game| game.source.key == key) else {
                self.notice("Game is no longer in the library".into(), cx);
                return;
            };
            let game = Arc::new(game.source.clone());
            let now = std::time::Instant::now();
            self.game_activity.insert(
                key.clone(),
                crate::game_activity::GameSession {
                    game: game.clone(),
                    activity: crate::game_activity::Activity::Starting(now),
                    started_at: now,
                    started_by_raesir: None,
                    last_checkpoint: None,
                    session_started_rfc3339: None,
                    started_instant: None,
                },
            );
            self.refresh_game_activity(cx);
            Some(game)
        } else {
            None
        };
        self.pending_action = Some(key.clone());
        let steam_operation = if kind == "update" {
            Some(raesir_backend::steam_control::Operation::Update)
        } else if kind == "install" {
            Some(raesir_backend::steam_control::Operation::Install)
        } else {
            self.games
                .iter()
                .find(|g| g.source.key == key)
                .and_then(|game| {
                    let action = match kind {
                        "install" => game.source.install.as_ref(),
                        "uninstall" => game.source.uninstall.as_ref(),
                        _ => None,
                    }?;
                    if let raesir_backend::model::ActionTarget::Steam { operation, .. } =
                        &action.target
                    {
                        Some(*operation)
                    } else {
                        None
                    }
                })
        };
        if let Some(operation) = steam_operation {
            self.download_failures_dismissed.remove(&key);
            self.download_operations.insert(
                key.clone(),
                raesir_backend::steam_control::Progress::starting(operation),
            );
            self.update_download_details(cx);
        }
        if kind == "uninstall"
            && steam_operation.is_none()
            && let Some(game) = self.games.iter().find(|g| g.source.key == key)
        {
            let title = game.title.clone();
            self.notice_until_replaced(format!("Uninstalling {title}…"), cx);
        }
        if launching && key.starts_with("epic_v2:") {
            self.watch_downloads(cx);
        }
        let backend = self.backend.clone();
        let steam_shader_target = launching
            .then(|| backend.steam_launch_target(&key))
            .flatten();
        cx.spawn(async move |this, cx| {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            if let Some((steam_root, appid, install_path)) = steam_shader_target {
                let ready_root = steam_root.clone();
                let ready_install = install_path.clone();
                let initial = cx
                    .background_executor()
                    .spawn(async move {
                        let _ = raesir_backend::client_control::ensure_steam_ready(
                            &ready_root,
                            appid,
                            &ready_install,
                        );
                        raesir_backend::steam_shader::process(&ready_root, appid).ok()
                    })
                    .await;
                if let Some(state) = initial.filter(|s| s.active) {
                    let skip_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let skip_for_map = skip_flag.clone();
                    let root_for_ui = steam_root.clone();
                    let key_for_ui = key.clone();
                    let _ = this.update(cx, |this, cx| {
                        this.shader_skips.insert(key_for_ui.clone(), skip_for_map);
                        if let Some(session) = this.game_activity.get_mut(&key_for_ui) {
                            session.activity = crate::game_activity::Activity::Shaders {
                                appid,
                                percent: state.percent(),
                                root: root_for_ui,
                            };
                            this.refresh_game_activity(cx);
                        }
                    });
                    let mut last_percent = state.percent();
                    let deadline =
                        std::time::Instant::now() + std::time::Duration::from_secs(20 * 60);
                    while std::time::Instant::now() < deadline {
                        let mut stopped = false;
                        for _ in 0..4 {
                            if skip_flag.load(std::sync::atomic::Ordering::SeqCst)
                                || this.update(cx, |this, _| this.closing).unwrap_or(true)
                            {
                                stopped = true;
                                break;
                            }
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(100))
                                .await;
                        }
                        if stopped {
                            break;
                        }
                        let poll_root = steam_root.clone();
                        let polled = cx
                            .background_executor()
                            .spawn(async move {
                                raesir_backend::steam_shader::poll(&poll_root).ok()
                            })
                            .await;
                        match polled {
                            Some(p) if p.active && p.appid == appid => {
                                let pct = p.percent();
                                if pct != last_percent {
                                    last_percent = pct;
                                    let key_for_ui = key.clone();
                                    let root_for_ui = steam_root.clone();
                                    let _ = this.update(cx, |this, cx| {
                                        if let Some(session) =
                                            this.game_activity.get_mut(&key_for_ui)
                                            && matches!(
                                                session.activity,
                                                crate::game_activity::Activity::Shaders { .. }
                                            )
                                        {
                                            session.activity =
                                                crate::game_activity::Activity::Shaders {
                                                    appid,
                                                    percent: pct,
                                                    root: root_for_ui,
                                                };
                                            this.refresh_game_activity(cx);
                                        }
                                    });
                                }
                            }
                            _ => break,
                        }
                    }
                    let key_for_ui = key.clone();
                    let aborted = this
                        .update(cx, |this, cx| {
                            this.shader_skips.remove(&key_for_ui);
                            if this.closing {
                                this.pending_action = None;
                                this.game_activity.remove(&key_for_ui);
                                return true;
                            }
                            if let Some(session) = this.game_activity.get_mut(&key_for_ui)
                                && matches!(
                                    session.activity,
                                    crate::game_activity::Activity::Shaders { .. }
                                )
                            {
                                session.activity = crate::game_activity::Activity::Starting(
                                    std::time::Instant::now(),
                                );
                                this.refresh_game_activity(cx);
                            }
                            false
                        })
                        .unwrap_or(true);
                    if aborted {
                        return;
                    }
                }
            }
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            let _ = steam_shader_target;
            let action_key = key.clone();
            let (result, new_game_session) = cx
                .background_executor()
                .spawn(async move {
                    let new_game_session = launch_game.as_deref().is_some_and(|game| {
                        raesir_backend::game_sessions::running(std::iter::once(game))
                            .is_ok_and(|games| games.is_empty())
                    });
                    (backend.action(&action_key, kind), new_game_session)
                })
                .await;
            let refresh = result.is_ok() && kind == "uninstall" && steam_operation.is_none();
            let modded = result.is_ok() && kind == "launch-modded";
            let opened_client = result.is_ok() && kind == "library";
            this.update(cx, |this, cx| {
                this.pending_action = None;
                if launching {
                    let redirected_to_update = result.is_ok()
                        && this
                            .backend
                            .current_download_progress()
                            .get(&key)
                            .is_some_and(|p| p.blocks_play());
                    if result.is_err() || redirected_to_update {
                        this.game_activity.remove(&key);
                        this.refresh_game_activity(cx);
                        if redirected_to_update {
                            this.set_download_progress(
                                this.backend.current_download_progress(),
                                cx,
                            );
                            this.watch_downloads(cx);
                        }
                    } else if let Some(session) = this.game_activity.get_mut(&key) {
                        this.backend.record_launched_game(&key);
                        let save_backend = this.backend.clone();
                        cx.background_executor()
                            .spawn(async move { save_backend.save_ui() })
                            .detach();
                        this.shell.borrow().refresh_tray_games();
                        if session.started_by_raesir.is_none() {
                            session.started_by_raesir = Some(new_game_session);
                        }
                        if matches!(session.activity, crate::game_activity::Activity::Starting(_)) {
                            session.activity =
                                crate::game_activity::Activity::Starting(std::time::Instant::now());
                        }
                        this.watch_game_activity(cx);
                    }
                }
                if steam_operation.is_some() {
                    this.set_download_progress(this.backend.current_download_progress(), cx);
                    this.watch_downloads(cx);
                    if let Err(error) = result {
                        if error == "EAC_SETUP_REQUIRED"
                            || raesir_backend::eac_setup::is_eac_error(&error)
                        {
                            this.open_eac_setup(cx);
                        } else {
                            this.notice(error, cx);
                        }
                    }
                } else {
                    match result {
                        Err(error) if error == "LAUNCH_DIAGNOSTIC" => {
                            if let Some(report) = this.backend.take_last_diagnostic() {
                                this.show_diagnostic(report, cx);
                            } else {
                                this.notice("The game exited immediately after launch.".into(), cx);
                            }
                        }
                        Err(error)
                            if error == "EAC_SETUP_REQUIRED"
                                || raesir_backend::eac_setup::is_eac_error(&error) =>
                        {
                            this.open_eac_setup(cx);
                        }
                        Err(error) => this.notice(error, cx),
                        Ok(_) if opened_client => {
                            let client = this
                                .games
                                .iter()
                                .find(|g| g.source.key == key)
                                .map(|g| raesir_backend::catalog::client_label(&g.source.client))
                                .unwrap_or("client");
                            this.notice(format!("Opening {client}…"), cx);
                        }
                        Ok(message) if !message.starts_with("Sent to ") => this.notice(message, cx),
                        _ => {}
                    }
                }
                if modded {
                    this.watch_modded(cx);
                }
                if opened_client {
                    this.watch_downloads(cx);
                }
                cx.notify();
            })
            .ok();
            // The uninstall command has finished by now, so the library can
            // show the result straight away.
            if refresh {
                this.update(cx, |this, cx| this.start_refresh(false, cx))
                    .ok();
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn choose_move_destination(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(game) = self.games.iter().find(|g| g.source.key == key) else {
            return;
        };
        let source = game.source.clone();
        let title = game.title.clone();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("Choose destination folder for {title}").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(target_parent) = paths.into_iter().next() else {
                return;
            };
            let Some(backend) = this
                .update(cx, |this, cx| {
                    this.download_failures_dismissed.remove(&key);
                    let mut initial = raesir_backend::steam_control::Progress::starting(
                        raesir_backend::steam_control::Operation::Move,
                    );
                    initial.controllable = false;
                    initial.phase = raesir_backend::steam_control::Phase::Downloading;
                    initial.percent = Some(0);
                    initial.detail = Some("Preparing move…".into());
                    this.download_operations.insert(key.clone(), initial);
                    this.update_download_details(cx);
                    this.watch_downloads(cx);
                    cx.notify();
                    this.backend.clone()
                })
                .ok()
            else {
                return;
            };
            let outcome = cx
                .background_executor()
                .spawn(async move { backend.run_move_game(&source, &target_parent) })
                .await;
            this.update(cx, |this, cx| {
                this.set_download_progress(this.backend.current_download_progress(), cx);
                match outcome {
                    Ok(_) => {
                        this.notice(format!("Moved {title}."), cx);
                        this.start_refresh(false, cx);
                    }
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn start_verify_game(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(game) = self.games.iter().find(|g| g.source.key == key) else {
            return;
        };
        let source = game.source.clone();
        let title = game.title.clone();
        self.download_failures_dismissed.remove(&key);
        let mut initial = raesir_backend::steam_control::Progress::starting(
            raesir_backend::steam_control::Operation::Verify,
        );
        initial.controllable = false;
        initial.phase = raesir_backend::steam_control::Phase::Downloading;
        initial.percent = Some(0);
        initial.detail = Some("Verifying files…".into());
        self.download_operations.insert(key.clone(), initial);
        self.update_download_details(cx);
        self.watch_downloads(cx);
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { backend.run_verify_game(&source) })
                .await;
            this.update(cx, |this, cx| {
                this.set_download_progress(this.backend.current_download_progress(), cx);
                match outcome {
                    Ok(msg) => this.notice(format!("{title}: {msg}"), cx),
                    Err(err) => this.notice(format!("{title}: {err}"), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn update_download_details(&self, cx: &mut Context<Self>) {
        if let Some(page) = &self.details {
            page.update(cx, |page, cx| page.library_changed(self, cx));
        }
    }

    pub(crate) fn check_game_updates(&mut self, force: bool, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (progress, errors) = cx
                .background_executor()
                .spawn(async move { backend.check_game_updates(force) })
                .await;
            this.update(cx, |this, cx| {
                this.set_download_progress(progress, cx);
                this.watch_downloads(cx);
                if let Some(error) = errors.first() {
                    if force || this.game_update_notice.as_ref() != Some(error) {
                        this.notice(error.clone(), cx);
                    }
                    this.game_update_notice = Some(error.clone());
                } else {
                    this.game_update_notice = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_game_updates(&mut self, cx: &mut Context<Self>) {
        if self.game_update_task.is_some() || self.closing {
            return;
        }
        self.game_update_task = Some(cx.spawn(async move |this, cx| {
            loop {
                if !this
                    .update(cx, |this, cx| {
                        if this.closing {
                            return false;
                        }
                        this.check_ferestre_cli(cx);
                        this.check_game_updates(false, cx);
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
            }
        }));
    }

    fn start_mod_updates(&mut self, cx: &mut Context<Self>) {
        if self.mod_update_task.is_some()
            || self.closing
            || !self.backend.mod_auto_updates_enabled()
        {
            return;
        }
        let backend = self.backend.clone();
        self.mod_update_task = Some(cx.spawn(async move |this, cx| {
            let mut startup = true;
            loop {
                let worker = backend.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { worker.auto_update_mods(startup) })
                    .await;
                startup = false;
                let keep = this
                    .update(cx, |this, cx| {
                        if this.closing {
                            return false;
                        }
                        match result {
                            Ok(Some((result, report))) => {
                                let changed = !result.updated.is_empty();
                                if let Some(report) = report {
                                    this.apply_report(report, cx);
                                }
                                let issue = result
                                    .issues
                                    .iter()
                                    .find(|i| !matches!(i.kind.as_str(), "deferred" | "unavailable"))
                                    .map(|i| i.message.clone());
                                if changed {
                                    this.notice(
                                        format!("{} mod updates installed", result.updated.len()),
                                        cx,
                                    );
                                } else if let Some(issue) = issue
                                    .as_ref()
                                    .filter(|i| this.mod_update_notice.as_ref() != Some(i))
                                {
                                    this.notice(issue.clone(), cx);
                                }
                                if issue.is_some() {
                                    this.mod_update_notice = issue;
                                }
                                if (changed || !result.issues.is_empty())
                                    && let Some(page) = &this.mods
                                {
                                    page.update(cx, |page, cx| page.refresh_after_updates(cx));
                                }
                            }
                            Err(error) => {
                                if this.mod_update_notice.as_ref() != Some(&error) {
                                    this.notice(format!("Mod updates: {error}"), cx);
                                }
                                this.mod_update_notice = Some(error);
                            }
                            _ => {}
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
                // Per-profile timestamps enforce hourly checks. A light timer
                // retries busy profiles soon after the game/proxy exits.
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
            }
        }));
    }

    fn watch_modded(&mut self, cx: &mut Context<Self>) {
        if self.mods_watching || self.closing {
            return;
        }
        self.mods_watching = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let refresh = backend.clone();
            if let Ok(report) = cx
                .background_executor()
                .spawn(async move { refresh.refresh_mods() })
                .await
            {
                this.update(cx, |this, cx| this.apply_report(report, cx))
                    .ok();
            }
            loop {
                cx.background_executor().timer(millis(1000)).await;
                let (active, errors) = backend.mod_launch_progress();
                let keep = this
                    .update(cx, |this, cx| {
                        for error in errors {
                            this.notice(error, cx);
                        }
                        this.mods_watching = active && !this.closing;
                        this.mods_watching
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn downloads_need_polling(&self) -> bool {
        use raesir_backend::steam_control::Phase;
        !self.closing
            && (self.download_operations.iter().any(|(key, progress)| {
                progress.active()
                    || progress.phase == Phase::Complete
                    || self.downloads_open
                        && key.starts_with("steam:")
                        && progress.phase == Phase::Available
            }) || self.backend.watch_client_downloads()
                || self
                    .pending_action
                    .as_deref()
                    .is_some_and(|key| key.starts_with("epic_v2:")))
    }

    pub(crate) fn watch_downloads(&mut self, cx: &mut Context<Self>) {
        if self.downloads_watching || !self.downloads_need_polling() {
            return;
        }
        self.downloads_watching = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let mut last_poll = raesir_backend::util::unix_now();
            loop {
                cx.background_executor().timer(millis(1000)).await;
                let poll = backend.clone();
                let progress = cx
                    .background_executor()
                    .spawn(async move { poll.download_progress() })
                    .await;
                let complete = progress
                    .values()
                    .any(|p| p.phase == raesir_backend::steam_control::Phase::Complete);
                let now = raesir_backend::util::unix_now();
                let stop = this
                    .update(cx, |this, cx| {
                        if this.closing {
                            this.downloads_watching = false;
                            return true;
                        }
                        let previous_speed = this.download_rates.label(&this.download_operations);
                        this.download_rates
                            .record(&progress, std::time::Instant::now());
                        // Progress changes always repaint; otherwise repaint only visible
                        // speed or countdown label changes.
                        if this.set_download_progress(progress, cx)
                            || this.downloads_open
                                && (previous_speed
                                    != this.download_rates.label(&this.download_operations)
                                    || this.download_operations.values().any(|job| {
                                        job.scheduled_at.is_some_and(|time| {
                                            time.saturating_sub(last_poll).div_ceil(60)
                                                != time.saturating_sub(now).div_ceil(60)
                                        })
                                    }))
                        {
                            cx.notify();
                        }
                        false
                    })
                    .unwrap_or(true);
                if stop {
                    return;
                }
                last_poll = now;
                if complete {
                    let scan = backend.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move { scan.scan() })
                        .await;
                    if let Ok(report) = result {
                        backend.finish_download_jobs();
                        this.update(cx, |this, cx| {
                            this.apply_report(report, cx);
                            cx.notify();
                        })
                        .ok();
                    }
                }
                // A new job can arrive while the completion scan awaits. Decide
                // whether to stop from current UI state, in the same update that
                // clears the flag, so a newly queued job always has a watcher.
                let active = this
                    .update(cx, |this, _| {
                        let active = this.downloads_need_polling();
                        if !active {
                            this.downloads_watching = false;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !active {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn request_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.borrow().can_close_to_tray() {
            self.close_to_tray_now(window, cx);
            return;
        }
        self.quit(cx);
    }

    pub fn close_to_tray_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.close_overlay_window(cx);
        self.close_toast_window(cx);
        self.overlay.watcher = None;
        self.details = None;
        self.mods = None;
        self.menu = false;
        self.downloads_open = false;
        self.game_menu = None;
        self.confirm = None;
        self.wheel.reset(0.);
        self.card_tilt.drop_all(window);
        self.artwork_cache.clear(window);
        let shell = self.shell.clone();
        if !crate::app_shell::AppShell::hide_window_to_tray(&shell, window, cx) {
            self.quit(cx);
        }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_window_close(window, cx);
    }

    pub fn quit(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let shell = self.shell.clone();
        crate::app_shell::AppShell::quit_app(&shell, None, cx);
    }

    pub fn request_launch_when_ready(&mut self, key: String, cx: &mut Context<Self>) {
        if self.games.iter().any(|g| g.source.key == key) {
            self.action(key, "launch", cx);
        } else {
            self.pending_launch = Some(key);
        }
    }

    pub fn create_shortcut(&mut self, key: String, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.create_shortcut(&key) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(message) => this.notice(message, cx),
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_close_to_tray(&mut self, cx: &mut Context<Self>) {
        let next = !self.backend.close_to_tray();
        self.backend.set_close_to_tray(next);
        let available = crate::app_shell::AppShell::sync_tray(&self.shell, cx);
        if next && !available {
            self.backend.set_close_to_tray(false);
            self.notice(
                "System tray is unavailable in this desktop session.".into(),
                cx,
            );
        }
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move { backend.save_ui() })
            .detach();
        cx.notify();
    }

    pub fn toggle_start_with_system(&mut self, cx: &mut Context<Self>) {
        let next = !self.backend.start_with_system();
        self.backend.set_start_with_system(next);
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let sync_result = backend.sync_autostart();
                    if sync_result.is_err() {
                        backend.set_start_with_system(!next);
                    }
                    backend.save_ui();
                    sync_result
                })
                .await;
            this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.notice(error, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn dismiss_app_update(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.app_update.take() else {
            return;
        };
        let version = state.release().version.clone();
        crate::app_shell::AppShell::dismiss_update(&self.shell, &version);
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move { backend.save_ui() })
            .detach();
        self.rows.remeasure_items(0..1);
        cx.notify();
    }

    pub fn cancel_app_update(&mut self, cx: &mut Context<Self>) {
        if let Some(crate::app_shell::AppUpdateState::Downloading { cancel, .. }) = &self.app_update
        {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        cx.notify();
    }

    pub fn start_app_update(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.app_update_task.is_some() {
            return;
        }
        let Some(crate::app_shell::AppUpdateState::Available(release)) = self.app_update.clone()
        else {
            return;
        };
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let shared_percent = Arc::new(std::sync::atomic::AtomicU8::new(u8::MAX));
        self.app_update = Some(crate::app_shell::AppUpdateState::Downloading {
            release: release.clone(),
            percent: None,
            cancel: cancel.clone(),
        });
        let backend = self.backend.clone();
        let bg_release = release.clone();
        let bg_cancel = cancel.clone();
        let bg_percent = shared_percent.clone();
        self.app_update_task = Some(cx.spawn(async move |this, cx| {
            let download_task = cx.background_executor().spawn(async move {
                backend.apply_app_update(&bg_release, &bg_cancel, &mut |progress| {
                    if let Some(pct) = progress.percent() {
                        bg_percent.store(pct, std::sync::atomic::Ordering::Relaxed);
                    }
                })
            });
            futures::pin_mut!(download_task);
            let result = loop {
                let tick = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(150));
                futures::pin_mut!(tick);
                match futures::future::select(download_task.as_mut(), tick).await {
                    futures::future::Either::Left((res, _)) => break res,
                    futures::future::Either::Right((_, _)) => {
                        let raw = shared_percent.load(std::sync::atomic::Ordering::Relaxed);
                        let pct = (raw <= 100).then_some(raw);
                        let _ = this.update(cx, |this, cx| {
                            if let Some(crate::app_shell::AppUpdateState::Downloading {
                                percent,
                                release,
                                ..
                            }) = &mut this.app_update
                            {
                                if pct == Some(100) {
                                    let rel = release.clone();
                                    this.app_update =
                                        Some(crate::app_shell::AppUpdateState::Installing(rel));
                                    cx.notify();
                                } else if *percent != pct {
                                    *percent = pct;
                                    cx.notify();
                                }
                            }
                        });
                    }
                }
            };
            this.update(cx, |this, cx| {
                this.app_update_task = None;
                match result {
                    Ok(prepared) => {
                        let shell = this.shell.clone();
                        crate::app_shell::AppShell::quit_app(&shell, Some(prepared), cx);
                    }
                    Err(raesir_backend::updater::UpdateError::Cancelled) => {
                        this.app_update =
                            Some(crate::app_shell::AppUpdateState::Available(release));
                        this.notice("Update cancelled".into(), cx);
                    }
                    Err(raesir_backend::updater::UpdateError::Failed(error)) => {
                        this.app_update =
                            Some(crate::app_shell::AppUpdateState::Available(release));
                        this.notice(error, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn save_zoom(&self, cx: &mut Context<Self>) {
        self.backend.set_zoom(self.zoom);
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move { backend.save_ui() })
            .detach();
    }

    fn set_store_claim_pending(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        if let Some(page) = &self.details {
            page.update(cx, |page, cx| page.set_store_claim_pending(key, cx));
        }
    }

    fn mark_store_offer_owned(&mut self, offer_key: &str, cx: &mut Context<Self>) {
        let matched_offer_game = self
            .store_listings
            .values()
            .flat_map(|listing| listing.offers.iter())
            .find(|offer| offer.game.key == offer_key)
            .map(|offer| offer.game.clone())
            .or_else(|| {
                self.details
                    .as_ref()
                    .and_then(|page| page.read(cx).store_offer_game(offer_key).cloned())
            });
        let updated = matched_offer_game
            .as_ref()
            .and_then(|target| crate::details::find_library_match(&self.games, target))
            .or_else(|| {
                self.games
                    .iter()
                    .find(|g| g.source.key == offer_key)
                    .map(|g| &g.source)
            })
            .cloned();
        for listing in self.store_listings.values_mut() {
            for offer in &mut listing.offers {
                if offer.game.key == offer_key {
                    offer.owned_on_store = true;
                    if let Some(game) = &updated {
                        offer.game = crate::details::merge_store_game(&offer.game, game);
                    } else {
                        offer.game.in_library = true;
                    }
                    offer.eligibility = raesir_backend::store_search::PurchaseEligibility {
                        verdict: raesir_backend::store_search::EligibilityVerdict::AlreadyOwned,
                        headline: format!(
                            "Owned on {}",
                            raesir_backend::store_search::store_display_name(&offer.game.store)
                        ),
                        detail: "Already in your library on this platform.".into(),
                        can_purchase: false,
                    };
                }
            }
            if listing.primary.key == offer_key {
                if let Some(game) = &updated {
                    listing.primary = crate::details::merge_store_game(&listing.primary, game);
                } else {
                    listing.primary.in_library = true;
                }
            }
        }
        if let Some(game) = &updated
            && let Some(entry) = self
                .store_games
                .iter_mut()
                .find(|g| g.source.key == offer_key)
        {
            entry.source = crate::details::merge_store_game(&entry.source, game);
        }
        if let Some(page) = &self.details {
            page.update(cx, |page, cx| {
                page.mark_store_offer_owned(offer_key, updated.as_ref(), cx);
            });
        }
        self.store_search_key = None;
    }

    pub fn claim_steam_free(
        &mut self,
        offer_key: String,
        appid: u32,
        install: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.store_claim_task.is_some() {
            return;
        }
        self.set_store_claim_pending(Some(offer_key.clone()), cx);
        self.notice_until_replaced(
            if install {
                format!("Adding and installing {title} on Steam…")
            } else {
                format!("Adding {title} to Steam library…")
            },
            cx,
        );
        let backend = self.backend.clone();
        let key_for_bg = offer_key.clone();
        let key_for_task = offer_key.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.claim_steam_free(&key_for_bg, appid, install) })
                .await;
            this.update(cx, |this, cx| {
                this.store_claim_task = None;
                this.set_store_claim_pending(None, cx);
                match result {
                    Ok(Some(report)) => {
                        this.apply_report(report, cx);
                        this.mark_store_offer_owned(&offer_key, cx);
                        if install {
                            this.set_download_progress(
                                this.backend.current_download_progress(),
                                cx,
                            );
                            this.watch_downloads(cx);
                            this.notice(format!("Installing {title} via Steam"), cx);
                        } else {
                            this.notice(format!("Added {title} to your Steam library"), cx);
                        }
                    }
                    Ok(None) => {
                        if install {
                            this.set_download_progress(
                                this.backend.current_download_progress(),
                                cx,
                            );
                            this.watch_downloads(cx);
                            this.notice(format!("Requested {title} install in Steam"), cx);
                        } else {
                            this.notice(format!("Sent {title} to Steam"), cx);
                        }
                    }
                    Err(error) => {
                        this.notice(error, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.store_claim_task = Some((key_for_task, task));
        cx.notify();
    }

    pub fn checkout_epic_v2(
        &mut self,
        offer_key: String,
        namespace: String,
        offer_id: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.store_claim_task.is_some() {
            return;
        }
        self.set_store_claim_pending(Some(offer_key.clone()), cx);
        self.notice_until_replaced(format!("Opening Epic Games checkout for {title}…"), cx);
        let backend = self.backend.clone();
        let key_for_task = offer_key.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.checkout_epic_v2(&namespace, &offer_id) })
                .await;
            this.update(cx, |this, cx| {
                this.store_claim_task = None;
                this.set_store_claim_pending(None, cx);
                match result {
                    Ok((true, Some(report))) => {
                        this.apply_report(report, cx);
                        this.mark_store_offer_owned(&offer_key, cx);
                        this.notice(format!("Added {title} to Epic Games v2"), cx);
                    }
                    Ok((true, None)) => {
                        this.mark_store_offer_owned(&offer_key, cx);
                        this.notice(format!("Added {title} to Epic Games v2"), cx);
                    }
                    Ok((false, _)) => {
                        this.notice = None;
                    }
                    Err(error) => {
                        this.notice(error, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.store_claim_task = Some((key_for_task, task));
        cx.notify();
    }

    pub fn refresh_uri_handlers_status(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let registered = cx
                .background_executor()
                .spawn(async move { backend.ensure_uri_handlers_on_startup() })
                .await;
            this.update(cx, |this, cx| {
                if this.uri_handlers_registered != registered {
                    this.uri_handlers_registered = registered;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn toggle_uri_handlers(&mut self, cx: &mut Context<Self>) {
        let target = !self.uri_handlers_registered;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_uri_handlers_registered(target) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(registered) => {
                        this.uri_handlers_registered = registered;
                        this.notice(
                            if registered {
                                "Raesir now handles nxm:// and ror2mm:// mod links".into()
                            } else {
                                "Unregistered Raesir as mod link handler".into()
                            },
                            cx,
                        );
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn watch_uri_inbox(&mut self, cx: &mut Context<Self>) {
        if self.uri_inbox_watching {
            return;
        }
        self.uri_inbox_watching = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.closing {
                            this.uri_inbox_watching = false;
                            return false;
                        }
                        if this.report.is_some() {
                            this.drain_uri_inbox(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn drain_uri_inbox(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.report.is_none() {
            return;
        }
        let uris = self.backend.drain_pending_uris();
        for raw in uris {
            self.handle_mod_uri(raw, cx);
        }
    }

    fn handle_mod_uri(&mut self, raw: String, cx: &mut Context<Self>) {
        use raesir_backend::mods::{ModUri, uri_handler};
        let parsed = match uri_handler::parse_mod_uri(&raw) {
            Ok(uri) => uri,
            Err(error) => {
                self.notice(error, cx);
                return;
            }
        };
        let Some(report) = self.report.clone() else {
            return;
        };
        match parsed {
            ModUri::Nxm(link) => {
                let Some(game) = uri_handler::match_nxm_game(&report.catalog, &link.domain).cloned()
                else {
                    self.notice(
                        format!("No installed game matched Nexus domain '{}'", link.domain),
                        cx,
                    );
                    return;
                };
                let title = game.title.clone();
                self.notice_until_replaced(
                    format!("Installing Nexus mod #{} for {title}…", link.mod_id),
                    cx,
                );
                let backend = self.backend.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.install_nxm_mod(&game, &link) })
                        .await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok((raesir_backend::mods::NexusInstall::Installed(_), report)) => {
                                if let Some(report) = report {
                                    this.apply_report(report, cx);
                                }
                                if let Some(mods) = &this.mods {
                                    mods.update(cx, |mods, cx| mods.refresh_mod_management(cx));
                                }
                                this.notice(format!("Installed Nexus mod for {title}"), cx);
                            }
                            Ok((raesir_backend::mods::NexusInstall::BrowserDownload, _)) => {
                                this.notice(
                                    "Sign in to Nexus Mods or download the archive from the browser"
                                        .into(),
                                    cx,
                                );
                            }
                            Ok((raesir_backend::mods::NexusInstall::ChooseFile(_), _)) => {
                                this.notice(
                                    "Select a file in the Mods page to install".into(),
                                    cx,
                                );
                            }
                            Err(error) => this.notice(error, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            ModUri::Ror2mm(link) => {
                let package_id = link.package_id();
                let open_game = self
                    .mods
                    .as_ref()
                    .map(|page| page.read(cx).game().clone())
                    .filter(|game| raesir_backend::mods::community(game).is_some());
                let candidates: Vec<_> = open_game
                    .into_iter()
                    .chain(
                        report
                            .catalog
                            .iter()
                            .filter(|g| {
                                raesir_backend::catalog::local(&g.installations)
                                    && raesir_backend::mods::community(g).is_some()
                            })
                            .cloned(),
                    )
                    .collect();
                if candidates.is_empty() {
                    self.notice(
                        format!("No local Thunderstore game found for {package_id}"),
                        cx,
                    );
                    return;
                }
                self.notice_until_replaced(format!("Installing {package_id}…"), cx);
                let backend = self.backend.clone();
                cx.spawn(async move |this, cx| {
                    let pkg = package_id.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            for game in candidates {
                                if let Ok(snapshot) = backend.mod_catalog(&game, false)
                                    && snapshot.packages.iter().any(|p| p.id == pkg)
                                {
                                    let (_, report) = backend.install_mod(&game, &pkg)?;
                                    return Ok((game.title, report));
                                }
                            }
                            Err(format!(
                                "No installed Thunderstore game lists {pkg}"
                            ))
                        })
                        .await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok((title, report)) => {
                                this.apply_report(report, cx);
                                if let Some(mods) = &this.mods {
                                    mods.update(cx, |mods, cx| mods.refresh_mod_management(cx));
                                }
                                this.notice(format!("Installed {package_id} for {title}"), cx);
                            }
                            Err(error) => this.notice(error, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }
}
