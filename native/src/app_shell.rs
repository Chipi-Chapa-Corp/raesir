use crate::{Launcher, backend::Backend, tray};
use futures::StreamExt;
use gpui::*;
use raesir_backend::{
    single_instance::{InstanceGuard, InstanceMessage},
    updater::{PreparedUpdate, Release},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Clone, Debug)]
pub enum AppUpdateState {
    Available(Release),
    Downloading {
        release: Release,
        percent: Option<u8>,
        cancel: Arc<AtomicBool>,
    },
    Installing(Release),
}

impl AppUpdateState {
    pub fn release(&self) -> &Release {
        match self {
            Self::Available(r) | Self::Downloading { release: r, .. } | Self::Installing(r) => r,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Installing(_))
    }
}

pub struct AppShell {
    pub backend: Arc<Backend>,
    window: Option<WindowHandle<Launcher>>,
    tray: Option<tray::TrayHandle>,
    tray_tx: futures::channel::mpsc::UnboundedSender<tray::TrayCommand>,
    instance_guard: Option<InstanceGuard>,
    quitting: bool,
    start_console: bool,
    pub available_update: Option<Release>,
}

pub type SharedShell = Rc<RefCell<AppShell>>;

impl AppShell {
    pub fn init(
        backend: Arc<Backend>,
        instance_guard: Option<InstanceGuard>,
        instance_rx: futures::channel::mpsc::UnboundedReceiver<InstanceMessage>,
        initial_launch: Option<String>,
        start_in_tray: bool,
        start_console: bool,
        cx: &mut App,
    ) -> SharedShell {
        let (tray_tx, mut tray_rx) = futures::channel::mpsc::unbounded();
        let shell = Rc::new(RefCell::new(Self {
            backend: backend.clone(),
            window: None,
            tray: None,
            tray_tx,
            instance_guard,
            quitting: false,
            start_console,
            available_update: None,
        }));

        if backend.close_to_tray() {
            Self::sync_tray(&shell, cx);
        }

        let tray_active = shell.borrow().tray.is_some();
        if start_in_tray && backend.close_to_tray() && tray_active {
            Self::bootstrap_tray_library(&shell, cx);
        } else {
            Self::show_window(&shell, initial_launch.clone(), cx);
        }

        if let Some(key) = initial_launch
            && start_in_tray
            && backend.close_to_tray()
            && tray_active
        {
            Self::launch_game_key(&shell, key, cx);
        }

        let shell_for_tray = shell.clone();
        cx.spawn(async move |cx| {
            while let Some(cmd) = tray_rx.next().await {
                let shell = shell_for_tray.clone();
                let _ = cx.update(move |cx| match cmd {
                    tray::TrayCommand::Show => Self::show_window(&shell, None, cx),
                    tray::TrayCommand::Toggle => Self::toggle_window(&shell, cx),
                    tray::TrayCommand::Launch(key) => Self::launch_game_key(&shell, key, cx),
                    tray::TrayCommand::Quit => Self::quit_app(&shell, None, cx),
                });
            }
        })
        .detach();

        let shell_for_ipc = shell.clone();
        cx.spawn(async move |cx| {
            let mut instance_rx = instance_rx;
            while let Some(msg) = instance_rx.next().await {
                let shell = shell_for_ipc.clone();
                let _ = cx.update(move |cx| {
                    if let Some(key) = msg.launch_key {
                        Self::launch_game_key(&shell, key, cx);
                    }
                    if msg.show {
                        Self::show_window(&shell, None, cx);
                    }
                });
            }
        })
        .detach();

        Self::check_for_app_update(&shell, cx);
        Self::start_background_playtime_tracker(&shell, cx);
        shell
    }

    fn start_background_playtime_tracker(shell: &SharedShell, cx: &mut App) {
        let shell_ref = shell.clone();
        let backend = shell.borrow().backend.clone();
        cx.spawn(async move |cx| {
            let mut tracker = crate::game_activity::PassivePlaytimeTracker::default();
            loop {
                cx.background_executor()
                    .timer(crate::game_activity::PASSIVE_POLL_INTERVAL)
                    .await;
                if cx.update(|_| shell_ref.borrow().quitting) {
                    break;
                }
                let Some(report) = backend.latest_report() else {
                    continue;
                };
                let candidates = crate::game_activity::non_steam_trackable_games(&report);
                if candidates.is_empty() {
                    continue;
                }
                let scan_candidates = candidates.clone();
                let observed = cx
                    .background_executor()
                    .spawn(async move {
                        raesir_backend::game_sessions::running(scan_candidates.iter())
                    })
                    .await;
                let Ok(observed) = observed else {
                    continue;
                };
                let delta = tracker.reconcile(&candidates, &observed);
                if delta.started.is_empty()
                    && delta.continued.is_empty()
                    && delta.finished.is_empty()
                {
                    continue;
                }
                let started = delta.started;
                let continued = delta.continued;
                let finished = delta.finished;
                let changed_keys: Vec<String> = started
                    .iter()
                    .map(|(k, _)| k.clone())
                    .chain(finished.iter().cloned())
                    .collect();
                let backend_io = backend.clone();
                cx.background_executor()
                    .spawn(async move {
                        for (key, title) in started {
                            backend_io.start_play_session(&key, &title);
                        }
                        for key in continued {
                            backend_io.checkpoint_play_session(&key);
                        }
                        for key in finished {
                            backend_io.finish_play_session(&key);
                        }
                    })
                    .await;
                if !changed_keys.is_empty() {
                    let _ = cx.update(|cx| {
                        let window = shell_ref.borrow().window;
                        if let Some(handle) = window {
                            let _ = handle.update(cx, |launcher, _, cx| {
                                if let Some(details) = &launcher.details {
                                    details.update(cx, |page, cx| {
                                        if changed_keys.iter().any(|k| k == page.game_key()) {
                                            page.refresh_playtime_history(cx);
                                        }
                                    });
                                }
                                launcher.refresh_statistics_if_open(cx);
                            });
                        }
                    });
                }
            }
        })
        .detach();
    }

    fn bootstrap_tray_library(shell: &SharedShell, cx: &mut App) {
        let backend = shell.borrow().backend.clone();
        let shell = shell.clone();
        cx.spawn(async move |cx| {
            let _ = cx
                .background_executor()
                .spawn(async move {
                    if backend.cached().ok().flatten().is_none() {
                        let _ = backend.scan();
                    }
                })
                .await;
            let _ = cx.update(|_| {
                shell.borrow().refresh_tray_games();
            });
        })
        .detach();
    }

    pub fn sync_tray(shell: &SharedShell, cx: &mut App) -> bool {
        let mut this = shell.borrow_mut();
        if this.backend.close_to_tray() {
            if this.tray.is_none() {
                let window_open = this.window.is_some();
                let recent = this.backend.tray_recent_games();
                this.tray = tray::TrayHandle::spawn(window_open, recent, this.tray_tx.clone());
            }
            let available = this.tray.is_some();
            cx.set_quit_mode(if available {
                QuitMode::Explicit
            } else {
                QuitMode::LastWindowClosed
            });
            available
        } else {
            if let Some(tray) = this.tray.take() {
                tray.shutdown();
            }
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            true
        }
    }

    pub fn refresh_tray_games(&self) {
        if let Some(tray) = &self.tray {
            tray.set_recent_games(self.backend.tray_recent_games());
        }
    }

    pub fn can_close_to_tray(&self) -> bool {
        !self.quitting && self.backend.close_to_tray() && self.tray.is_some()
    }

    pub fn hide_window_to_tray(shell: &SharedShell, window: &mut Window, _cx: &mut App) -> bool {
        let mut this = shell.borrow_mut();
        if !this.can_close_to_tray() {
            return false;
        }
        this.window = None;
        if let Some(tray) = &this.tray {
            tray.set_window_open(false);
        }
        drop(this);
        window.remove_window();
        true
    }

    pub fn show_window(shell: &SharedShell, launch_key: Option<String>, cx: &mut App) {
        let existing = shell.borrow().window;
        if let Some(handle) = existing {
            let updated = handle.update(cx, |launcher, window, cx| {
                window.activate();
                if let Some(key) = launch_key.clone() {
                    launcher.request_launch_when_ready(key, cx);
                }
            });
            if updated.is_ok() {
                cx.activate(true);
                return;
            }
            shell.borrow_mut().window = None;
        }

        let (backend, update, start_console) = {
            let this = shell.borrow();
            (
                this.backend.clone(),
                this.available_update.clone(),
                this.start_console,
            )
        };
        let bounds = Bounds::centered(None, size(px(1440.), px(960.)), cx);
        let initial_bounds = if start_console {
            WindowBounds::Fullscreen(bounds)
        } else {
            WindowBounds::Maximized(bounds)
        };
        let shell_for_window = shell.clone();
        let launch_for_window = launch_key;
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(initial_bounds),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Raesir".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some(raesir_backend::storage::APP_ID.into()),
                    icon: Some(Arc::new(
                        image_codec::load_from_memory(include_bytes!("../../build/icon.png"))
                            .expect("bundled Raesir icon")
                            .into_rgba8(),
                    )),
                    window_min_size: Some(size(px(600.), px(700.))),
                    inactive_frame_interval: std::env::var_os("RAESIR_LIMIT_BACKGROUND")
                        .map(|_| millis(33)),
                    ..Default::default()
                },
                move |window, cx| {
                    #[cfg(windows)]
                    crate::hide_windows_border(window);
                    #[cfg(target_os = "linux")]
                    if let Err(error) = crate::hide_x11_frame(window) {
                        eprintln!("Could not hide the native X11 frame: {error}");
                    }
                    let root = cx.new(|cx| {
                        let mut launcher = Launcher::new(
                            backend.clone(),
                            shell_for_window.clone(),
                            start_console,
                            window,
                            cx,
                        );
                        if let Some(release) = update {
                            launcher.app_update = Some(AppUpdateState::Available(release));
                        }
                        launcher
                    });
                    let weak = root.downgrade();
                    window.on_window_should_close(cx, move |window, cx| {
                        weak.update(cx, |this, cx| this.request_window_close(window, cx))
                            .ok();
                        false
                    });
                    root.update(cx, |this, cx| {
                        if let Some(key) = launch_for_window {
                            this.pending_launch = Some(key);
                        }
                        this.start(cx);
                    });
                    root
                },
            )
            .expect("open Raesir window");

        {
            let mut this = shell.borrow_mut();
            this.window = Some(handle);
            if let Some(tray) = &this.tray {
                tray.set_window_open(true);
            }
        }
        cx.activate(true);
    }

    pub fn toggle_window(shell: &SharedShell, cx: &mut App) {
        let existing = {
            let this = shell.borrow();
            this.can_close_to_tray().then_some(this.window).flatten()
        };
        if let Some(handle) = existing {
            let closed = handle.update(cx, |launcher, window, cx| {
                launcher.close_to_tray_now(window, cx);
            });
            if closed.is_ok() {
                return;
            }
            shell.borrow_mut().window = None;
        }
        Self::show_window(shell, None, cx);
    }

    pub fn launch_game_key(shell: &SharedShell, key: String, cx: &mut App) {
        let existing = shell.borrow().window;
        if let Some(handle) = existing
            && handle
                .update(cx, |launcher, _, cx| {
                    launcher.request_launch_when_ready(key.clone(), cx);
                })
                .is_ok()
        {
            return;
        }
        let backend = shell.borrow().backend.clone();
        let shell_ref = shell.clone();
        cx.spawn(async move |cx| {
            let launch_key = key.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if backend.latest_report().is_none()
                        && backend.cached().ok().flatten().is_none()
                    {
                        let _ = backend.scan();
                    }
                    let outcome = backend.action(&launch_key, "launch");
                    if outcome.is_ok() {
                        backend.record_launched_game(&launch_key);
                        backend.save_ui();
                    }
                    outcome
                })
                .await;
            let _ = cx.update(|_| {
                if let Err(error) = result {
                    eprintln!("Could not launch {key}: {error}");
                }
                shell_ref.borrow().refresh_tray_games();
            });
        })
        .detach();
    }

    pub fn check_for_app_update(shell: &SharedShell, cx: &mut App) {
        let backend = shell.borrow().backend.clone();
        // Strict Flatpak guard: never check or display update UI on Flatpak.
        if !backend.app_install_kind().self_update_allowed() {
            return;
        }
        let shell_ref = shell.clone();
        cx.spawn(async move |cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.check_app_update() })
                .await;
            if let Ok(Some(release)) = result {
                let _ = cx.update(|cx| {
                    let window = {
                        let mut this = shell_ref.borrow_mut();
                        this.available_update = Some(release.clone());
                        this.window
                    };
                    if let Some(handle) = window {
                        let _ = handle.update(cx, |launcher, _, cx| {
                            if launcher.app_update.is_none() {
                                launcher.app_update = Some(AppUpdateState::Available(release));
                                launcher.rows.remeasure_items(0..1);
                                cx.notify();
                            }
                        });
                    }
                });
            }
        })
        .detach();
    }

    pub fn dismiss_update(shell: &SharedShell, version: &str) {
        let mut this = shell.borrow_mut();
        if this
            .available_update
            .as_ref()
            .is_some_and(|r| r.version == version)
        {
            this.available_update = None;
        }
        this.backend.set_dismissed_app_update(Some(version));
    }

    pub fn quit_app(shell: &SharedShell, relaunch: Option<PreparedUpdate>, cx: &mut App) {
        let (backend, window) = {
            let mut this = shell.borrow_mut();
            if this.quitting {
                return;
            }
            this.quitting = true;
            if let Some(guard) = this.instance_guard.take() {
                guard.close();
            }
            if let Some(tray) = this.tray.take() {
                tray.shutdown();
            }
            this.backend.begin_closing();
            (this.backend.clone(), this.window.take())
        };
        if let Some(handle) = window {
            let _ = handle.update(cx, |launcher, _, cx| {
                launcher.closing = true;
                launcher.details = None;
                launcher.wheel.reset(0.);
                cx.notify();
            });
        }
        let shell_ref = shell.clone();
        cx.spawn(async move |cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.shutdown() })
                .await;
            let _ = cx.update(|cx| match result {
                Ok(()) => {
                    if let Some(prepared) = relaunch
                        && let Err(error) =
                            raesir_backend::updater::launch_prepared_update(&prepared)
                    {
                        eprintln!("Could not relaunch updated Raesir: {error}");
                    }
                    cx.quit();
                }
                Err(error) => {
                    shell_ref.borrow_mut().quitting = false;
                    if let Some(handle) = window {
                        shell_ref.borrow_mut().window = Some(handle);
                        let _ = handle.update(cx, |launcher, _, cx| {
                            launcher.closing = false;
                            launcher.syncing = false;
                            launcher.notice(error, cx);
                            cx.notify();
                        });
                    }
                }
            });
        })
        .detach();
    }
}
