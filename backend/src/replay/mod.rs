pub mod backend;
pub mod config;
#[cfg(target_os = "linux")]
pub mod gst_ffi;
pub mod info;
pub mod ipc;
pub mod library;
#[cfg(target_os = "linux")]
pub mod native_linux;
pub mod plan;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod ring;
pub mod trim;

use backend::{
    ActiveSession, BackendCapability, RecorderState, ReplayBackend, ReplayCommand,
    ReplayStateMachine, ReplayStatus, RunningRecorder, platform_backend,
};
use config::{ReplayConfig, ReplayOptions};
use library::{CaptureKind, GameCapture, move_staged_replay, register_capture, unix_now};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Debug)]
pub struct SavedReplay {
    pub capture: GameCapture,
    pub trimmed_overlay_secs: f64,
}

pub struct Manager {
    data_dir: PathBuf,
    backend: Box<dyn ReplayBackend>,
    state: Arc<Mutex<ManagerState>>,
}

struct ManagerState {
    config: ReplayConfig,
    capability: Option<BackendCapability>,
    machine: ReplayStateMachine,
    recorder: Option<Box<dyn RunningRecorder>>,
    active_options: Option<ReplayOptions>,
}

impl Manager {
    pub fn new(data_dir: &Path) -> Self {
        let config = ReplayConfig::load(data_dir);
        Self {
            data_dir: data_dir.to_path_buf(),
            backend: platform_backend(data_dir),
            state: Arc::new(Mutex::new(ManagerState {
                config,
                capability: None,
                machine: ReplayStateMachine::default(),
                recorder: None,
                active_options: None,
            })),
        }
    }

    pub fn config(&self) -> ReplayConfig {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config
            .clone()
    }

    pub fn update_config(&self, config: ReplayConfig) -> Result<(), String> {
        let cleaned = config.sanitized();
        cleaned.save(&self.data_dir)?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.config = cleaned;
        Ok(())
    }

    pub fn detect(&self) -> BackendCapability {
        let cap = self.backend.detect();
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .capability = Some(cap.clone());
        cap
    }

    pub fn cached_capability(&self) -> Option<BackendCapability> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .capability
            .clone()
    }

    pub fn status(&self) -> ReplayStatus {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .machine
            .status
            .clone()
    }

    pub fn set_overlay_open(&self, open: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .machine
            .set_overlay_open(open, Instant::now());
    }

    pub fn set_disabled_for_session(&self, disabled: bool) {
        let active = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.machine.disabled_for_session = disabled;
            guard.machine.active_game.clone()
        };
        self.sync_active_game(active, &[]);
    }

    pub fn sync_active_game(&self, active: Option<ActiveSession>, game_audio_names: &[String]) {
        let capability = self
            .cached_capability()
            .unwrap_or_else(|| self.detect());

        let (command, prev_recorder, info, pids) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let same_running = active.as_ref().is_some_and(|a| {
                guard
                    .machine
                    .active_game
                    .as_ref()
                    .is_some_and(|cur| cur.game_key == a.game_key)
                    && guard.recorder.is_some()
                    && !guard.machine.disabled_for_session
                    && guard
                        .active_options
                        .as_ref()
                        .is_some_and(|opts| *opts == guard.config.resolve_for_game(&a.game_key).options)
                    && guard.config.resolve_for_game(&a.game_key).enabled
            });
            if same_running {
                return;
            }
            let pids = active
                .as_ref()
                .map(|a| a.pids.clone())
                .unwrap_or_default();
            let config = guard.config.clone();
            let cmd = guard.machine.reconcile(&config, &capability, active);
            let prev = guard.recorder.take();
            guard.active_options = None;
            (cmd, prev, capability.info().cloned(), pids)
        };

        if let Some(prev) = prev_recorder {
            prev.stop();
        }

        if let ReplayCommand::Start { options, .. } = command
            && let Some(info) = info
        {
            let staging_dir = options
                .resolved_save_dir(&self.data_dir)
                .join(".raesir-replay-staging");
            let state_ref = self.state.clone();
            let on_state = Arc::new(move |recorder_state: RecorderState| {
                state_ref
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .machine
                    .apply_recorder_state(recorder_state);
            });
            match self.backend.start(
                &options,
                &info,
                &pids,
                game_audio_names,
                staging_dir,
                on_state,
            ) {
                Ok(recorder) => {
                    let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recorder = Some(recorder);
                    guard.active_options = Some(options);
                }
                Err(error) => {
                    self.state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .machine
                        .status = ReplayStatus::Unavailable(error);
                }
            }
        }
    }

    pub fn save_replay(&self) -> Result<SavedReplay, String> {
        let (staged, game, options, trim_secs, codec, lossless) = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let game = guard
                .machine
                .active_game
                .clone()
                .ok_or_else(|| "No running game to save a replay for".to_owned())?;
            let options = guard
                .active_options
                .clone()
                .unwrap_or_else(|| guard.config.resolve_for_game(&game.game_key).options);
            let recorder = guard
                .recorder
                .as_ref()
                .ok_or_else(|| "Instant replay recorder is not running".to_owned())?;
            let trim_secs = guard
                .machine
                .overlay_trim_seconds(Instant::now(), options.overlay_trim_margin_secs);
            let save_secs = options.duration_secs + trim_secs.ceil() as u32;
            let (codec, lossless) = match &guard.machine.status {
                ReplayStatus::Recording {
                    codec, lossless, ..
                } => (Some(*codec), *lossless),
                _ => (Some(options.codec), options.is_lossless()),
            };
            let staged = recorder.save(save_secs)?;
            (staged, game, options, trim_secs, codec, lossless)
        };

        let save_root = options.resolved_save_dir(&self.data_dir);
        let final_path = move_staged_replay(&staged, &save_root, &game.game_title)?;
        if trim_secs >= 0.25 {
            trim::trim_end_in_background(final_path.clone(), trim_secs);
        }
        let thumb_dir = self.data_dir.join("capture-thumbs");
        let thumb_name = format!(
            "{}.jpg",
            final_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("replay")
        );
        let thumbnail = trim::generate_thumbnail(&final_path, &thumb_dir.join(thumb_name)).ok();

        let capture = GameCapture {
            id: uuid::Uuid::new_v4().to_string(),
            game_key: game.game_key,
            game_title: game.game_title,
            kind: CaptureKind::Replay,
            path: final_path,
            thumbnail,
            created_at: unix_now(),
            duration_secs: Some(options.duration_secs),
            codec,
            lossless,
        };
        register_capture(&self.data_dir, capture.clone())?;
        Ok(SavedReplay {
            capture,
            trimmed_overlay_secs: trim_secs,
        })
    }

    pub fn shutdown(&self) {
        let prev = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.active_options = None;
            guard.machine.active_game = None;
            guard.machine.status = ReplayStatus::Off;
            guard.recorder.take()
        };
        if let Some(prev) = prev {
            prev.stop();
        }
    }
}
