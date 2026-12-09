use super::{
    config::{EnableSource, ReplayCodec, ReplayConfig, ReplayOptions},
    info::{HardwareInfo, Screen},
    ipc,
    plan::{Encoding, Plan, app_audio},
};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const FLATPAK_GSR_ID: &str = "com.dec05eba.gpu_screen_recorder";
const GSR_BINARY: &str = "gpu-screen-recorder";
const READY_AFTER: Duration = Duration::from_secs(2);
const MIN_RUN: Duration = Duration::from_secs(5);
const HEALTHY_AFTER: Duration = Duration::from_secs(120);
const RESTART_BACKOFF: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];

static NEXT_SOCKET: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendCapability {
    Ready {
        backend_name: String,
        info: HardwareInfo,
    },
    Unavailable {
        backend_name: String,
        reason: String,
    },
}

impl BackendCapability {
    pub fn info(&self) -> Option<&HardwareInfo> {
        match self {
            Self::Ready { info, .. } => Some(info),
            Self::Unavailable { .. } => None,
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecorderState {
    Starting,
    Recording {
        monitor: String,
        codec: ReplayCodec,
        vulkan: bool,
        lossless: bool,
    },
    Failed(String),
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayStatus {
    Off,
    Idle,
    OffForGame,
    OffForSession,
    Starting,
    Recording {
        monitor: String,
        codec: ReplayCodec,
        vulkan: bool,
        lossless: bool,
    },
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSession {
    pub game_key: String,
    pub game_title: String,
    pub pids: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct ReplayStateMachine {
    pub status: ReplayStatus,
    pub active_game: Option<ActiveSession>,
    pub disabled_for_session: bool,
    pub overlay_opened_at: Option<Instant>,
}

impl Default for ReplayStateMachine {
    fn default() -> Self {
        Self {
            status: ReplayStatus::Off,
            active_game: None,
            disabled_for_session: false,
            overlay_opened_at: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayCommand {
    None,
    Start {
        game_key: String,
        options: ReplayOptions,
    },
    Stop,
}

impl ReplayStateMachine {
    pub fn reconcile(
        &mut self,
        config: &ReplayConfig,
        capability: &BackendCapability,
        active_game: Option<ActiveSession>,
    ) -> ReplayCommand {
        let game_changed = self.active_game.as_ref().map(|g| g.game_key.as_str())
            != active_game.as_ref().map(|g| g.game_key.as_str());
        if game_changed {
            self.disabled_for_session = false;
        }
        self.active_game = active_game;

        let Some(game) = &self.active_game else {
            self.status = if config.enabled {
                match capability {
                    BackendCapability::Ready { .. } => ReplayStatus::Idle,
                    BackendCapability::Unavailable { reason, .. } => {
                        ReplayStatus::Unavailable(reason.clone())
                    }
                }
            } else {
                ReplayStatus::Off
            };
            return ReplayCommand::Stop;
        };

        let resolved = config.resolve_for_game(&game.game_key);
        if !resolved.enabled {
            self.status = match resolved.source {
                EnableSource::GameOverride => ReplayStatus::OffForGame,
                EnableSource::Global => ReplayStatus::Off,
            };
            return ReplayCommand::Stop;
        }

        if self.disabled_for_session {
            self.status = ReplayStatus::OffForSession;
            return ReplayCommand::Stop;
        }

        if let BackendCapability::Unavailable { reason, .. } = capability {
            self.status = ReplayStatus::Unavailable(reason.clone());
            return ReplayCommand::Stop;
        }

        self.status = ReplayStatus::Starting;
        ReplayCommand::Start {
            game_key: game.game_key.clone(),
            options: resolved.options,
        }
    }

    pub fn apply_recorder_state(&mut self, state: RecorderState) {
        self.status = match state {
            RecorderState::Starting => ReplayStatus::Starting,
            RecorderState::Recording {
                monitor,
                codec,
                vulkan,
                lossless,
            } => ReplayStatus::Recording {
                monitor,
                codec,
                vulkan,
                lossless,
            },
            RecorderState::Failed(reason) => ReplayStatus::Unavailable(reason),
            RecorderState::Stopped => {
                if self.disabled_for_session {
                    ReplayStatus::OffForSession
                } else if self.active_game.is_some() {
                    ReplayStatus::Off
                } else {
                    ReplayStatus::Idle
                }
            }
        };
    }

    pub fn set_overlay_open(&mut self, open: bool, now: Instant) {
        self.overlay_opened_at = open.then_some(now);
    }

    pub fn overlay_trim_seconds(&self, now: Instant, margin_secs: u32) -> f64 {
        let Some(opened_at) = self.overlay_opened_at else {
            return 0.0;
        };
        now.saturating_duration_since(opened_at)
            .as_secs_f64()
            .min(f64::from(margin_secs))
    }
}

pub trait RunningRecorder: Send + Sync {
    fn state(&self) -> RecorderState;
    fn save(&self, seconds: u32) -> Result<PathBuf, String>;
    fn stop(&self);
}

pub trait ReplayBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn detect(&self) -> BackendCapability;
    fn start(
        &self,
        options: &ReplayOptions,
        info: &HardwareInfo,
        game_pids: &[u32],
        game_audio_names: &[String],
        staging_dir: PathBuf,
        on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
    ) -> Result<Box<dyn RunningRecorder>, String>;
}

pub fn platform_backend(data_dir: &std::path::Path) -> Box<dyn ReplayBackend> {
    #[cfg(target_os = "linux")]
    {
        Box::new(super::native_linux::NativeLinuxReplayBackend::new(
            data_dir.to_path_buf(),
        ))
    }
    #[cfg(target_os = "windows")]
    {
        let _ = data_dir;
        Box::new(WindowsReplayBackend)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = data_dir;
        Box::new(UnsupportedReplayBackend)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GsrProgram {
    Native(PathBuf),
    Flatpak,
}

impl GsrProgram {
    pub fn find() -> Option<Self> {
        if let Some(path) = in_path(GSR_BINARY) {
            return Some(Self::Native(path));
        }
        in_path("flatpak")?;
        let ok = Command::new("flatpak")
            .args(["info", FLATPAK_GSR_ID])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(Self::Flatpak)
    }

    pub fn command(&self) -> Command {
        match self {
            Self::Native(path) => Command::new(path),
            Self::Flatpak => {
                let mut cmd = Command::new("flatpak");
                cmd.args(["run", &format!("--command={GSR_BINARY}"), FLATPAK_GSR_ID]);
                cmd
            }
        }
    }

    pub fn info(&self) -> Result<HardwareInfo, String> {
        let mut cmd = self.command();
        cmd.arg("--info").stdin(Stdio::null());
        clean_env(&mut cmd);
        let out = cmd
            .output()
            .map_err(|e| format!("Could not run gpu-screen-recorder --info: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let line = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("--info failed")
                .trim()
                .to_owned();
            return Err(line);
        }
        Ok(HardwareInfo::parse_gsr_info(&String::from_utf8_lossy(
            &out.stdout,
        )))
    }

    pub fn socket_path(&self) -> PathBuf {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = match self {
            Self::Native(_) => runtime.join("raesir"),
            Self::Flatpak => runtime.join("app").join(FLATPAK_GSR_ID),
        };
        let _ = std::fs::create_dir_all(&dir);
        let n = NEXT_SOCKET.fetch_add(1, Ordering::Relaxed);
        dir.join(format!("raesir-replay-{}-{n}.sock", std::process::id()))
    }
}

pub struct GsrBackend;

impl ReplayBackend for GsrBackend {
    fn name(&self) -> &'static str {
        "gpu-screen-recorder"
    }

    fn detect(&self) -> BackendCapability {
        let Some(program) = GsrProgram::find() else {
            return BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: "Install gpu-screen-recorder (6.0+) for zero-copy GPU instant replay."
                    .into(),
            };
        };
        match program.info() {
            Ok(info) if !info.recent_enough() => BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: format!(
                    "gpu-screen-recorder {} is too old; version 6.0.0+ is required for IPC replay.",
                    info.version_text()
                ),
            },
            Ok(info) if info.screens.is_empty() => BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: "No captureable monitor was reported by gpu-screen-recorder.".into(),
            },
            Ok(info) if info.codec_for(ReplayCodec::Hevc).is_none() => {
                BackendCapability::Unavailable {
                    backend_name: self.name().into(),
                    reason: "No GPU hardware video encoder (NVENC / VA-API / Vulkan Video) found."
                        .into(),
                }
            }
            Ok(info) => BackendCapability::Ready {
                backend_name: self.name().into(),
                info,
            },
            Err(reason) => BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason,
            },
        }
    }

    fn start(
        &self,
        options: &ReplayOptions,
        info: &HardwareInfo,
        game_pids: &[u32],
        game_audio_names: &[String],
        staging_dir: PathBuf,
        on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
    ) -> Result<Box<dyn RunningRecorder>, String> {
        let program = GsrProgram::find()
            .ok_or_else(|| "gpu-screen-recorder is not installed".to_owned())?;
        let codec = info
            .codec_for(options.codec)
            .ok_or_else(|| "No compatible GPU encoder found".to_owned())?;
        let vulkan = info.uses_vulkan(options.encoder, codec);
        let screen = select_target_screen(&info.screens, game_pids)
            .ok_or_else(|| "No capture monitor available".to_owned())?;
        let encoding = Encoding {
            codec,
            vulkan,
            lossless: options.is_lossless(),
        };
        let plan = Plan::new(
            options,
            screen,
            encoding,
            app_audio(game_audio_names),
            staging_dir,
            program.socket_path(),
        );
        let recorder = GsrRecorder::start(program, plan, on_state)
            .map_err(|e| format!("Could not start replay supervisor: {e}"))?;
        Ok(Box::new(recorder))
    }
}

struct GsrShared {
    socket: PathBuf,
    cancel: AtomicBool,
    state: Mutex<RecorderState>,
    on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
}

impl GsrShared {
    fn set(&self, state: RecorderState) {
        let mut current = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if *current != state {
            *current = state.clone();
            drop(current);
            (self.on_state)(state);
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn pause(&self, duration: Duration) -> bool {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            if self.cancelled() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        self.cancelled()
    }
}

pub struct GsrRecorder {
    shared: Arc<GsrShared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl GsrRecorder {
    pub fn start(
        program: GsrProgram,
        plan: Plan,
        on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(GsrShared {
            socket: plan.socket.clone(),
            cancel: AtomicBool::new(false),
            state: Mutex::new(RecorderState::Starting),
            on_state,
        });
        let worker_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("raesir-gsr-supervisor".into())
            .spawn(move || supervise(&worker_shared, &program, plan))?;
        Ok(Self {
            shared,
            thread: Mutex::new(Some(thread)),
        })
    }
}

impl RunningRecorder for GsrRecorder {
    fn state(&self) -> RecorderState {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn save(&self, seconds: u32) -> Result<PathBuf, String> {
        if let RecorderState::Failed(why) = self.state() {
            return Err(why);
        }
        ipc::save_replay(&self.shared.socket, seconds)
    }

    fn stop(&self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self
            .thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for GsrRecorder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn supervise(shared: &GsrShared, program: &GsrProgram, mut plan: Plan) {
    let _ = std::fs::create_dir_all(&plan.out_dir);
    let mut restarts = 0;
    loop {
        let _ = std::fs::remove_file(&plan.socket);
        shared.set(RecorderState::Starting);
        let started = Instant::now();
        let mut cmd = program.command();
        cmd.args(plan.args())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        clean_env(&mut cmd);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                shared.set(RecorderState::Failed(format!(
                    "gpu-screen-recorder could not start: {error}"
                )));
                return;
            }
        };

        let last_error = Arc::new(Mutex::new(None::<String>));
        let stderr_reader = child.stderr.take().map(|stderr| {
            let last_error = last_error.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    parse_gsr_log_line(&line, &mut last_error.lock().unwrap_or_else(|e| e.into_inner()));
                }
            })
        });

        let mut ready = false;
        let exit_code = loop {
            if shared.cancelled() {
                terminate_child(&mut child);
                break None;
            }
            match child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) => {
                    if !ready && started.elapsed() >= READY_AFTER {
                        ready = true;
                        shared.set(RecorderState::Recording {
                            monitor: plan.screen.name.clone(),
                            codec: plan.encoding.codec,
                            vulkan: plan.encoding.vulkan,
                            lossless: plan.encoding.lossless,
                        });
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(_) => break None,
            }
        };

        if let Some(reader) = stderr_reader {
            let _ = reader.join();
        }
        if shared.cancelled() {
            break;
        }

        let err_line = last_error.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let why = describe_gsr_exit(exit_code, err_line);
        let ran = started.elapsed();

        if ran < MIN_RUN && plan.encoding.vulkan {
            plan.encoding.vulkan = false;
            continue;
        }
        if ran >= HEALTHY_AFTER {
            restarts = 0;
        }
        if ran < MIN_RUN || restarts >= RESTART_BACKOFF.len() {
            shared.set(RecorderState::Failed(why));
            let _ = std::fs::remove_file(&plan.socket);
            return;
        }
        if shared.pause(RESTART_BACKOFF[restarts]) {
            break;
        }
        restarts += 1;
    }
    let _ = std::fs::remove_file(&plan.socket);
    shared.set(RecorderState::Stopped);
}

fn terminate_child(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = child.kill();

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn parse_gsr_log_line(line: &str, last_error: &mut Option<String>) {
    let line = line.trim();
    if let Some(error) = line.strip_prefix("gsr error:") {
        *last_error = Some(error.trim().to_owned());
    }
}

pub fn describe_gsr_exit(code: Option<i32>, last_error: Option<String>) -> String {
    let known = match code {
        Some(2) => Some("No hardware-capable GPU was found for replay capture"),
        Some(3) => Some("Screen capture failed"),
        Some(22) => Some("Graphics libraries could not be loaded"),
        Some(50) => Some("Selected audio source was not found"),
        Some(51) => Some("Selected monitor was not found"),
        Some(52) | Some(54) => Some("GPU cannot encode the selected codec or lossless profile"),
        Some(53) => Some("GPU cannot encode at the selected resolution"),
        Some(126) | Some(127) => Some("No permission to capture the screen (gsr-kms-server)"),
        _ => None,
    };
    match (known, last_error) {
        (Some(msg), _) => msg.to_owned(),
        (None, Some(err)) => err,
        (None, None) => match code {
            Some(c) => format!("gpu-screen-recorder exited with code {c}"),
            None => "gpu-screen-recorder was stopped by a signal".into(),
        },
    }
}

pub fn pick_hyprland_monitor(
    monitors: &serde_json::Value,
    clients: &serde_json::Value,
    game_pids: &[u32],
) -> Option<String> {
    let monitors = monitors.as_array()?;
    let name_of = |id: i64| {
        monitors
            .iter()
            .find(|m| m["id"].as_i64() == Some(id))
            .and_then(|m| m["name"].as_str())
    };
    let game = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["mapped"].as_bool().unwrap_or(true)
                && !c["hidden"].as_bool().unwrap_or(false)
                && c["pid"]
                    .as_u64()
                    .and_then(|p| u32::try_from(p).ok())
                    .is_some_and(|pid| game_pids.contains(&pid))
        })
        .max_by_key(|c| c["fullscreen"].as_i64().unwrap_or(0) > 0);
    game.and_then(|c| c["monitor"].as_i64())
        .and_then(name_of)
        .or_else(|| {
            monitors
                .iter()
                .find(|m| m["focused"].as_bool() == Some(true))
                .and_then(|m| m["name"].as_str())
        })
        .or_else(|| monitors.first().and_then(|m| m["name"].as_str()))
        .map(str::to_owned)
}

fn select_target_screen(screens: &[Screen], game_pids: &[u32]) -> Option<Screen> {
    if screens.is_empty() {
        return None;
    }
    if screens.len() == 1 {
        return Some(screens[0].clone());
    }
    if let Some(name) = detect_hyprland_monitor(game_pids)
        && let Some(screen) = screens.iter().find(|s| s.name == name)
    {
        return Some(screen.clone());
    }
    Some(screens[0].clone())
}

fn detect_hyprland_monitor(game_pids: &[u32]) -> Option<String> {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return None;
    }
    let monitors = Command::new("hyprctl")
        .args(["monitors", "-j"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())?;
    let clients = Command::new("hyprctl")
        .args(["clients", "-j"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or(serde_json::Value::Null);
    pick_hyprland_monitor(&monitors, &clients, game_pids)
}

fn clean_env(cmd: &mut Command) {
    const EXACT: [&str; 6] = [
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
        "LD_AUDIT",
        "APPIMAGE",
        "APPDIR",
        "OWD",
    ];
    const PREFIX: [&str; 6] = [
        "MANGOHUD",
        "ENABLE_VKBASALT",
        "OBS_VKCAPTURE",
        "DXVK_",
        "VKD3D_",
        "PROTON_",
    ];
    for (key, _) in std::env::vars_os() {
        let Some(k) = key.to_str() else { continue };
        if EXACT.contains(&k) || PREFIX.iter().any(|p| k.starts_with(p)) {
            cmd.env_remove(&key);
        }
    }
}

fn in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

#[cfg(target_os = "windows")]
pub struct WindowsReplayBackend;

#[cfg(target_os = "windows")]
impl ReplayBackend for WindowsReplayBackend {
    fn name(&self) -> &'static str {
        "Windows Graphics Capture / Media Foundation"
    }

    fn detect(&self) -> BackendCapability {
        BackendCapability::Unavailable {
            backend_name: self.name().into(),
            reason: "Windows hardware instant replay capture backend is not yet enabled on this build; configuration is saved and ready.".into(),
        }
    }

    fn start(
        &self,
        _options: &ReplayOptions,
        _info: &HardwareInfo,
        _game_pids: &[u32],
        _game_audio_names: &[String],
        _staging_dir: PathBuf,
        _on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
    ) -> Result<Box<dyn RunningRecorder>, String> {
        Err("Windows hardware instant replay capture is not available in this build".into())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub struct UnsupportedReplayBackend;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
impl ReplayBackend for UnsupportedReplayBackend {
    fn name(&self) -> &'static str {
        "Unsupported"
    }

    fn detect(&self) -> BackendCapability {
        BackendCapability::Unavailable {
            backend_name: self.name().into(),
            reason: "Hardware instant replay is not supported on this operating system.".into(),
        }
    }

    fn start(
        &self,
        _options: &ReplayOptions,
        _info: &HardwareInfo,
        _game_pids: &[u32],
        _game_audio_names: &[String],
        _staging_dir: PathBuf,
        _on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
    ) -> Result<Box<dyn RunningRecorder>, String> {
        Err("Hardware instant replay is not supported on this OS".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::config::GameReplayOverride;

    fn ready_cap() -> BackendCapability {
        BackendCapability::Ready {
            backend_name: "gpu-screen-recorder".into(),
            info: HardwareInfo {
                version: Some((6, 1, 4)),
                vendor: "nvidia".into(),
                codecs: vec!["hevc".into(), "hevc_vulkan".into()],
                screens: vec![Screen {
                    name: "DP-1".into(),
                    width: 2560,
                    height: 1440,
                }],
                ..Default::default()
            },
        }
    }

    #[test]
    fn state_machine_handles_global_override_session_disable_and_overlay_trim() {
        let mut sm = ReplayStateMachine::default();
        let mut cfg = ReplayConfig::default();
        let cap = ready_cap();

        assert_eq!(sm.reconcile(&cfg, &cap, None), ReplayCommand::Stop);
        assert_eq!(sm.status, ReplayStatus::Off);

        cfg.enabled = true;
        assert_eq!(sm.reconcile(&cfg, &cap, None), ReplayCommand::Stop);
        assert_eq!(sm.status, ReplayStatus::Idle);

        let game = ActiveSession {
            game_key: "steam:1245620".into(),
            game_title: "Elden Ring".into(),
            pids: vec![1001],
        };
        assert!(matches!(
            sm.reconcile(&cfg, &cap, Some(game.clone())),
            ReplayCommand::Start { .. }
        ));
        assert_eq!(sm.status, ReplayStatus::Starting);

        sm.apply_recorder_state(RecorderState::Recording {
            monitor: "DP-1".into(),
            codec: ReplayCodec::Hevc,
            vulkan: true,
            lossless: false,
        });
        assert!(matches!(
            sm.status,
            ReplayStatus::Recording {
                vulkan: true,
                lossless: false,
                ..
            }
        ));

        let t0 = Instant::now();
        sm.set_overlay_open(true, t0);
        assert!((sm.overlay_trim_seconds(t0 + Duration::from_secs(3), 5) - 3.0).abs() < 0.01);
        assert!((sm.overlay_trim_seconds(t0 + Duration::from_secs(12), 5) - 5.0).abs() < 0.01);
        sm.set_overlay_open(false, t0 + Duration::from_secs(12));
        assert_eq!(sm.overlay_trim_seconds(t0 + Duration::from_secs(15), 5), 0.0);

        sm.disabled_for_session = true;
        assert_eq!(
            sm.reconcile(&cfg, &cap, Some(game.clone())),
            ReplayCommand::Stop
        );
        assert_eq!(sm.status, ReplayStatus::OffForSession);

        cfg.set_game_override(
            "steam:1245620".into(),
            GameReplayOverride {
                enabled: Some(false),
                ..Default::default()
            },
        );
        sm.disabled_for_session = false;
        assert_eq!(sm.reconcile(&cfg, &cap, Some(game)), ReplayCommand::Stop);
        assert_eq!(sm.status, ReplayStatus::OffForGame);
    }

    #[test]
    fn hyprland_monitor_picker_prefers_fullscreen_game_then_focused_monitor() {
        let monitors = serde_json::json!([
            {"id": 0, "name": "DP-1", "focused": true},
            {"id": 1, "name": "HDMI-A-1", "focused": false}
        ]);
        let clients = serde_json::json!([
            {"pid": 10, "monitor": 0, "mapped": true, "hidden": false, "fullscreen": 0},
            {"pid": 20, "monitor": 1, "mapped": true, "hidden": false, "fullscreen": 2}
        ]);
        assert_eq!(
            pick_hyprland_monitor(&monitors, &clients, &[20]).as_deref(),
            Some("HDMI-A-1")
        );
        assert_eq!(
            pick_hyprland_monitor(&monitors, &clients, &[999]).as_deref(),
            Some("DP-1")
        );
    }

    #[cfg(unix)]
    #[test]
    fn vulkan_failure_automatically_falls_back_to_native_encoder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("calls.log");
        let bin = dir.path().join("fake-gsr");
        std::fs::write(
            &bin,
            format!("#!/bin/sh\necho \"$@\" >> {}\nexit 1\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let plan = Plan::new(
            &ReplayOptions::default(),
            Screen {
                name: "DP-1".into(),
                width: 1920,
                height: 1080,
            },
            Encoding {
                codec: ReplayCodec::Hevc,
                vulkan: true,
                lossless: false,
            },
            None,
            dir.path().join("out"),
            dir.path().join("gsr.sock"),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let rec = GsrRecorder::start(
            GsrProgram::Native(bin),
            plan,
            Arc::new(move |s| {
                let _ = tx.send(s);
            }),
        )
        .unwrap();
        while let Ok(state) = rx.recv_timeout(Duration::from_secs(10)) {
            if matches!(state, RecorderState::Failed(_)) {
                break;
            }
        }
        rec.stop();

        let calls = std::fs::read_to_string(log).unwrap();
        let codecs: Vec<&str> = calls
            .lines()
            .map(|l| l.split(" -k ").nth(1).unwrap().split(' ').next().unwrap())
            .collect();
        assert_eq!(codecs, ["hevc_vulkan", "hevc"]);
    }

    #[test]
    fn gsr_exit_descriptions_and_log_parsing_work() {
        assert_eq!(
            describe_gsr_exit(Some(51), Some("ignored".into())),
            "Selected monitor was not found"
        );
        assert_eq!(
            describe_gsr_exit(Some(1), Some("failed to open display".into())),
            "failed to open display"
        );
        let mut last = None;
        parse_gsr_log_line("gsr error: encoder busy", &mut last);
        parse_gsr_log_line("gsr info: ok", &mut last);
        assert_eq!(last.as_deref(), Some("encoder busy"));
    }
}
