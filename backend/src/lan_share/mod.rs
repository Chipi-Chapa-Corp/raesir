pub mod exec;
pub mod server;

pub use exec::{CommandJob, CommandState, ExecMode, JobKind, SshStatus};
use crate::{emulation, platform, storage};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, TcpListener, UdpSocket},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

pub const DEFAULT_PORT: u16 = 8787;
const MAX_RECENT_EVENTS: usize = 30;
const MAX_SNIPPETS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareTarget {
    Share,
    Downloads,
    SwitchRoms,
    WiiuRoms,
    SwitchKeys,
}

impl ShareTarget {
    pub const ALL: [Self; 5] = [
        Self::Share,
        Self::Downloads,
        Self::SwitchRoms,
        Self::WiiuRoms,
        Self::SwitchKeys,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Share => "share",
            Self::Downloads => "downloads",
            Self::SwitchRoms => "switch_roms",
            Self::WiiuRoms => "wiiu_roms",
            Self::SwitchKeys => "switch_keys",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "share" | "" => Some(Self::Share),
            "downloads" => Some(Self::Downloads),
            "switch_roms" => Some(Self::SwitchRoms),
            "wiiu_roms" => Some(Self::WiiuRoms),
            "switch_keys" => Some(Self::SwitchKeys),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Share => "Share",
            Self::Downloads => "Downloads",
            Self::SwitchRoms => "Switch ROMs",
            Self::WiiuRoms => "Wii U ROMs",
            Self::SwitchKeys => "Switch Keys",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareSnippet {
    pub id: String,
    pub label: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferKind {
    Upload,
    Download,
    Snippet,
    Import,
    Diag,
    Command,
    Ssh,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferEvent {
    pub kind: TransferKind,
    pub summary: String,
    pub timestamp: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanShareConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_session_only")]
    pub session_only: bool,
    #[serde(default)]
    pub exec_mode: ExecMode,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub share_dir: String,
    #[serde(default)]
    pub snippets: Vec<ShareSnippet>,
}

fn default_session_only() -> bool {
    true
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for LanShareConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            session_only: true,
            exec_mode: ExecMode::ManualApprove,
            port: DEFAULT_PORT,
            share_dir: default_share_dir().to_string_lossy().into_owned(),
            snippets: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TargetInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub path: String,
    pub exists: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SharedFileEntry {
    pub name: String,
    pub rel_path: String,
    pub full_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub kind: &'static str,
    pub clean_title: Option<String>,
    pub launch_options: Option<String>,
    pub is_update: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanShareStatus {
    pub running: bool,
    pub enabled: bool,
    pub session_only: bool,
    pub exec_mode: ExecMode,
    pub session_pin: String,
    pub port: u16,
    pub bound_port: u16,
    pub urls: Vec<String>,
    pub share_dir: PathBuf,
    pub last_error: Option<String>,
    pub snippets: Vec<ShareSnippet>,
    pub recent_events: Vec<TransferEvent>,
    pub pending_commands: Vec<CommandJob>,
    pub recent_commands: Vec<CommandJob>,
    pub ssh: SshStatus,
    pub revision: u64,
}

pub fn default_share_dir() -> PathBuf {
    if let Some(home) = platform::home() {
        let public = home.join("Public");
        if public.is_dir() {
            return public;
        }
        return home.join("Downloads").join("RaesirShare");
    }
    PathBuf::from("RaesirShare")
}

pub fn resolve_target_dir(config: &LanShareConfig, target: ShareTarget) -> PathBuf {
    let home = platform::home().unwrap_or_else(|| PathBuf::from("."));
    match target {
        ShareTarget::Share => {
            if config.share_dir.trim().is_empty() {
                default_share_dir()
            } else {
                PathBuf::from(config.share_dir.trim())
            }
        }
        ShareTarget::Downloads => home.join("Downloads"),
        ShareTarget::SwitchRoms => {
            let preferred = home.join("Games/ROMs/switch");
            let emudeck = home.join("Emulation/roms/switch");
            if !preferred.exists() && emudeck.is_dir() {
                emudeck
            } else {
                preferred
            }
        }
        ShareTarget::WiiuRoms => {
            let preferred = home.join("Games/ROMs/wiiu");
            let emudeck = home.join("Emulation/roms/wiiu");
            if !preferred.exists() && emudeck.is_dir() {
                emudeck
            } else {
                preferred
            }
        }
        ShareTarget::SwitchKeys => emulation::setup::switch_keys_dirs(&home)
            .into_iter()
            .next()
            .map(|(_, path)| path)
            .unwrap_or_else(|| home.join(".local/share/eden/keys")),
    }
}

pub fn sanitize_rel_path(rel: &str) -> Result<PathBuf, String> {
    let trimmed = rel.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return Ok(PathBuf::new());
    }
    if trimmed.contains('\0') || trimmed.contains('\\') {
        return Err("Invalid path characters".into());
    }
    let mut out = PathBuf::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Path traversal is not allowed".into());
            }
        }
    }
    Ok(out)
}

pub fn sanitize_filename(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err("Invalid filename".into());
    }
    Ok(trimmed.to_owned())
}

pub fn classify_file(name: &str, full_path: &Path) -> (&'static str, Option<String>, Option<String>, bool) {
    let lower = name.to_ascii_lowercase();
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let full_str = full_path.to_string_lossy();
    let is_switch = matches!(ext, "nsp" | "xci" | "nca" | "nro");
    let is_wiiu = matches!(ext, "wua" | "rpx" | "wud" | "wux");
    if is_switch || is_wiiu {
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name);
        let title = emulation::clean_rom_title(stem);
        let is_update = is_switch && lower.contains("800]");
        let opts = (!is_update).then(|| format!("-f -g \"{full_str}\""));
        return (
            if is_switch { "switch_rom" } else { "wiiu_rom" },
            Some(title),
            opts,
            is_update,
        );
    }
    if ext == "keys" || lower == "prod.keys" || lower == "title.keys" {
        return ("key", None, None, false);
    }
    if matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg") {
        return ("image", None, None, false);
    }
    if matches!(ext, "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst") {
        return ("archive", None, None, false);
    }
    ("file", None, None, false)
}

pub fn list_entries(root: &Path, rel: &Path) -> Result<Vec<SharedFileEntry>, String> {
    let dir = if rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let read = fs::read_dir(&dir).map_err(|e| format!("Cannot read {}: {e}", dir.display()))?;
    let mut entries = Vec::new();
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let full = item.path();
        let Ok(meta) = item.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        let rel_path = if rel.as_os_str().is_empty() {
            name.clone()
        } else {
            format!("{}/{}", rel.to_string_lossy().replace('\\', "/"), name)
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (kind, clean_title, launch_options, is_update) = if is_dir {
            ("dir", None, None, false)
        } else {
            classify_file(&name, &full)
        };
        entries.push(SharedFileEntry {
            name,
            rel_path,
            full_path: full.to_string_lossy().into_owned(),
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            modified,
            kind,
            clean_title,
            launch_options,
            is_update,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

pub fn discover_lan_ips() -> Vec<Ipv4Addr> {
    let mut ips = Vec::new();
    for probe in ["1.1.1.1:80", "192.168.1.1:80", "10.0.0.1:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
            && sock.connect(probe).is_ok()
            && let Ok(addr) = sock.local_addr()
            && let IpAddr::V4(v4) = addr.ip()
            && !v4.is_loopback()
            && !v4.is_link_local()
            && !ips.contains(&v4)
        {
            ips.push(v4);
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(fib) = fs::read_to_string("/proc/net/fib_trie") {
        let mut prev_ip: Option<Ipv4Addr> = None;
        for line in fib.lines() {
            let trimmed = line.trim();
            if trimmed.contains("/32 host LOCAL") {
                if let Some(ip) = prev_ip
                    && !ip.is_loopback()
                    && !ip.is_link_local()
                    && !ip.is_multicast()
                    && !ips.contains(&ip)
                {
                    ips.push(ip);
                }
            }
            if let Some(rest) = trimmed.strip_prefix("|-- ")
                && let Ok(ip) = rest.trim().parse::<Ipv4Addr>()
            {
                prev_ip = Some(ip);
            }
        }
    }
    ips
}

pub fn format_urls(port: u16) -> Vec<String> {
    let ips = discover_lan_ips();
    if ips.is_empty() {
        return vec![format!("http://127.0.0.1:{port}")];
    }
    ips.into_iter()
        .map(|ip| format!("http://{ip}:{port}"))
        .collect()
}

pub fn hostname() -> String {
    #[cfg(unix)]
    if let Ok(name) = fs::read_to_string("/etc/hostname") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Raesir".to_owned())
}

struct SharedInner {
    data_dir: PathBuf,
    ssh_home: Option<PathBuf>,
    config: Mutex<LanShareConfig>,
    events: Mutex<Vec<TransferEvent>>,
    jobs: Mutex<exec::JobStore>,
    session_pin: Mutex<String>,
    last_error: Mutex<Option<String>>,
    revision: AtomicU64,
    library_dirty: AtomicBool,
}

impl SharedInner {
    fn config_path(&self) -> PathBuf {
        self.data_dir.join("lan_share.json")
    }

    fn save_config(&self, cfg: &LanShareConfig) -> Result<(), String> {
        storage::write_json(&self.config_path(), cfg)
    }

    fn record_event(&self, kind: TransferKind, summary: String) {
        let mut guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            0,
            TransferEvent {
                kind,
                summary,
                timestamp: Utc::now().format("%H:%M:%S").to_string(),
            },
        );
        guard.truncate(MAX_RECENT_EVENTS);
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    fn add_snippet(&self, label: String, text: String) -> Result<ShareSnippet, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("Text cannot be empty".into());
        }
        let clean_label = label.trim();
        let snippet = ShareSnippet {
            id: uuid::Uuid::new_v4().to_string(),
            label: if clean_label.is_empty() {
                trimmed
                    .lines()
                    .next()
                    .unwrap_or("Snippet")
                    .chars()
                    .take(40)
                    .collect()
            } else {
                clean_label.to_owned()
            },
            text: trimmed.to_owned(),
            created_at: Utc::now().format("%H:%M").to_string(),
        };
        let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        cfg.snippets.insert(0, snippet.clone());
        cfg.snippets.truncate(MAX_SNIPPETS);
        self.save_config(&cfg)?;
        drop(cfg);
        self.record_event(TransferKind::Snippet, format!("Snippet: {}", snippet.label));
        Ok(snippet)
    }

    fn remove_snippet(&self, id: &str) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        let before = cfg.snippets.len();
        cfg.snippets.retain(|s| s.id != id);
        let removed = cfg.snippets.len() != before;
        if removed {
            self.save_config(&cfg)?;
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
        Ok(removed)
    }
}

struct RunningServer {
    stop: Arc<AtomicBool>,
    bound_port: u16,
    thread: Option<JoinHandle<()>>,
}

pub struct Manager {
    inner: Arc<SharedInner>,
    server: Mutex<Option<RunningServer>>,
}

impl Manager {
    pub fn new(data_dir: PathBuf) -> Self {
        Self::new_with_autostart(data_dir, true)
    }

    pub fn new_with_autostart(data_dir: PathBuf, allow_autostart: bool) -> Self {
        Self::with_ssh_home(data_dir, platform::home(), allow_autostart)
    }

    fn with_ssh_home(data_dir: PathBuf, ssh_home: Option<PathBuf>, allow_autostart: bool) -> Self {
        let cfg_path = data_dir.join("lan_share.json");
        let mut config: LanShareConfig = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if config.port == 0 {
            config.port = DEFAULT_PORT;
        }
        if config.share_dir.trim().is_empty() {
            config.share_dir = default_share_dir().to_string_lossy().into_owned();
        }
        let autostart = allow_autostart && config.enabled && !config.session_only;
        let manager = Self {
            inner: Arc::new(SharedInner {
                data_dir,
                ssh_home,
                config: Mutex::new(config),
                events: Mutex::new(Vec::new()),
                jobs: Mutex::new(exec::JobStore::default()),
                session_pin: Mutex::new(exec::generate_session_pin()),
                last_error: Mutex::new(None),
                revision: AtomicU64::new(1),
                library_dirty: AtomicBool::new(false),
            }),
            server: Mutex::new(None),
        };
        if autostart {
            let _ = manager.start();
        }
        manager
    }

    pub fn shutdown(&self) {
        let running = self
            .server
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut srv) = running {
            srv.stop.store(true, Ordering::Release);
            let _ = std::net::TcpStream::connect(("127.0.0.1", srv.bound_port));
            if let Some(handle) = srv.thread.take() {
                let _ = handle.join();
            }
        }
    }

    pub fn status(&self) -> LanShareStatus {
        let cfg = self
            .inner
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let events = self
            .inner
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let last_error = self
            .inner
            .last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let server_guard = self.server.lock().unwrap_or_else(|e| e.into_inner());
        let (running, bound_port) = match server_guard.as_ref() {
            Some(srv) => (true, srv.bound_port),
            None => (false, cfg.port),
        };
        let urls = if running {
            format_urls(bound_port)
        } else {
            Vec::new()
        };
        let (pending_commands, recent_commands) = {
            let guard = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
            (guard.pending(), guard.recent())
        };
        let session_pin = self
            .inner
            .session_pin
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        LanShareStatus {
            running,
            enabled: cfg.enabled,
            session_only: cfg.session_only,
            exec_mode: cfg.exec_mode,
            session_pin,
            port: cfg.port,
            bound_port,
            urls,
            share_dir: resolve_target_dir(&cfg, ShareTarget::Share),
            last_error,
            snippets: cfg.snippets,
            recent_events: events,
            pending_commands,
            recent_commands,
            ssh: exec::read_ssh_status(),
            revision: self.inner.revision.load(Ordering::Relaxed),
        }
    }

    pub fn take_library_dirty(&self) -> bool {
        self.inner.library_dirty.swap(false, Ordering::AcqRel)
    }

    pub fn start(&self) -> Result<LanShareStatus, String> {
        let mut srv_guard = self.server.lock().unwrap_or_else(|e| e.into_inner());
        if srv_guard.is_some() {
            drop(srv_guard);
            return Ok(self.status());
        }
        let cfg = {
            let mut guard = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.session_only {
                guard.enabled = true;
                let _ = self.inner.save_config(&guard);
            }
            guard.clone()
        };
        *self
            .inner
            .session_pin
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = exec::generate_session_pin();
        let share_dir = resolve_target_dir(&cfg, ShareTarget::Share);
        let _ = fs::create_dir_all(&share_dir);

        let listener = TcpListener::bind(("0.0.0.0", cfg.port))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
            .map_err(|e| {
                let msg = format!("Could not start LAN Share server: {e}");
                *self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(msg.clone());
                msg
            })?;
        let bound_port = listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(cfg.port);
        *self.inner.last_error.lock().unwrap_or_else(|e| e.into_inner()) = None;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let inner = self.inner.clone();
        let thread = thread::Builder::new()
            .name("raesir-lan-share".into())
            .spawn(move || {
                server::serve_loop(listener, stop_clone, inner);
            })
            .map_err(|e| format!("Could not spawn LAN Share thread: {e}"))?;

        *srv_guard = Some(RunningServer {
            stop,
            bound_port,
            thread: Some(thread),
        });
        drop(srv_guard);
        self.inner.revision.fetch_add(1, Ordering::Relaxed);
        Ok(self.status())
    }

    pub fn stop(&self) {
        let running = {
            let mut srv_guard = self.server.lock().unwrap_or_else(|e| e.into_inner());
            srv_guard.take()
        };
        if let Some(mut srv) = running {
            srv.stop.store(true, Ordering::Release);
            let _ = std::net::TcpStream::connect(("127.0.0.1", srv.bound_port));
            if let Some(handle) = srv.thread.take() {
                let _ = handle.join();
            }
        }
        {
            let mut guard = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
            guard.enabled = false;
            let _ = self.inner.save_config(&guard);
        }
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear_secrets();
        self.inner.revision.fetch_add(1, Ordering::Relaxed);
    }

    pub fn set_exec_mode(&self, mode: ExecMode) -> Result<LanShareStatus, String> {
        let mut guard = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.exec_mode = mode;
        self.inner.save_config(&guard)?;
        drop(guard);
        self.inner.revision.fetch_add(1, Ordering::Relaxed);
        Ok(self.status())
    }

    pub fn set_session_only(&self, session_only: bool) -> Result<LanShareStatus, String> {
        let running = self.server.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        let mut guard = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.session_only = session_only;
        guard.enabled = !session_only && running;
        self.inner.save_config(&guard)?;
        drop(guard);
        self.inner.revision.fetch_add(1, Ordering::Relaxed);
        Ok(self.status())
    }

    pub fn pending_commands(&self) -> Vec<CommandJob> {
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending()
    }

    pub fn approve_command(&self, id: &str) -> bool {
        let taken = self
            .inner
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take_for_approval(id);
        let Some((job, pw)) = taken else {
            return false;
        };
        self.inner.record_event(
            job_event_kind(&job),
            format!(
                "Approved {}{}",
                if job.as_root { "[ROOT] " } else { "" },
                job.command
            ),
        );
        let cwd = {
            let cfg = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
            resolve_target_dir(&cfg, ShareTarget::Share)
        };
        let inner = self.inner.clone();
        let _ = thread::Builder::new()
            .name("raesir-lan-exec".into())
            .spawn(move || {
                match job.kind {
                    JobKind::Command => exec::run_job_sync(&inner.jobs, job, pw, &cwd),
                    JobKind::SshKey => {
                        exec::run_ssh_key_job(&inner.jobs, job, inner.ssh_home.as_deref());
                    }
                }
                inner.revision.fetch_add(1, Ordering::Relaxed);
            });
        true
    }

    pub fn deny_command(&self, id: &str) -> bool {
        let denied = self
            .inner
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .deny(id);
        if let Some(job) = denied {
            self.inner
                .record_event(job_event_kind(&job), format!("Denied: {}", job.command));
            true
        } else {
            false
        }
    }

    pub fn set_share_dir(&self, path: PathBuf) -> Result<LanShareStatus, String> {
        fs::create_dir_all(&path)
            .map_err(|e| format!("Could not create {}: {e}", path.display()))?;
        let mut guard = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.share_dir = path.to_string_lossy().into_owned();
        self.inner.save_config(&guard)?;
        drop(guard);
        self.inner.revision.fetch_add(1, Ordering::Relaxed);
        Ok(self.status())
    }

    pub fn set_port(&self, port: u16) -> Result<LanShareStatus, String> {
        if port < 1024 {
            return Err("Port must be between 1024 and 65535".into());
        }
        let was_running = self.server.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        if was_running {
            self.stop();
        }
        {
            let mut guard = self.inner.config.lock().unwrap_or_else(|e| e.into_inner());
            guard.port = port;
            self.inner.save_config(&guard)?;
        }
        if was_running {
            self.start()
        } else {
            self.inner.revision.fetch_add(1, Ordering::Relaxed);
            Ok(self.status())
        }
    }

    pub fn add_snippet(&self, label: String, text: String) -> Result<ShareSnippet, String> {
        self.inner.add_snippet(label, text)
    }

    pub fn remove_snippet(&self, id: &str) -> Result<bool, String> {
        self.inner.remove_snippet(id)
    }

    pub fn list_share_files(&self) -> Vec<SharedFileEntry> {
        let cfg = self
            .inner
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let root = resolve_target_dir(&cfg, ShareTarget::Share);
        list_entries(&root, Path::new("")).unwrap_or_default()
    }
}

fn job_event_kind(job: &CommandJob) -> TransferKind {
    match job.kind {
        JobKind::Command => TransferKind::Command,
        JobKind::SshKey => TransferKind::Ssh,
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn http_raw(port: u16, raw: &[u8]) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(raw).unwrap();
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).unwrap();
        let split = resp
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("http header separator");
        let head = String::from_utf8_lossy(&resp[..split]).into_owned();
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, head, resp[split + 4..].to_vec())
    }

    #[test]
    fn sanitize_rejects_traversal() {
        assert!(sanitize_rel_path("../etc/passwd").is_err());
        assert!(sanitize_rel_path("a/../../b").is_err());
        assert!(sanitize_rel_path("a\\b").is_err());
        assert_eq!(sanitize_rel_path("games/switch").unwrap(), PathBuf::from("games/switch"));
        assert!(sanitize_filename("../evil").is_err());
        assert!(sanitize_filename("a/b").is_err());
        assert_eq!(sanitize_filename("Kirby [v0].nsp").unwrap(), "Kirby [v0].nsp");
    }

    #[test]
    fn classify_switch_and_wiiu_roms() {
        let p = Path::new("/home/deck/Downloads/Kirby and the Forgotten Land [01004D300C5AE000][v0].nsp");
        let (kind, title, opts, is_update) =
            classify_file("Kirby and the Forgotten Land [01004D300C5AE000][v0].nsp", p);
        assert_eq!(kind, "switch_rom");
        assert_eq!(title.as_deref(), Some("Kirby and the Forgotten Land"));
        assert!(!is_update);
        assert!(opts.unwrap().contains("-f -g \"/home/deck/Downloads/Kirby"));

        let (_, _, upd_opts, upd) =
            classify_file("Kirby [01004D300C5AE800][v65536].nsp", p);
        assert!(upd);
        assert!(upd_opts.is_none());

        let (key_kind, _, _, _) = classify_file("prod.keys", Path::new("/tmp/prod.keys"));
        assert_eq!(key_kind, "key");
    }

    #[test]
    fn server_end_to_end_upload_download_range_snippets_and_diag() {
        let dir = tempfile::tempdir().unwrap();
        let share_dir = dir.path().join("share");
        let mgr = Manager::new_with_autostart(dir.path().to_path_buf(), false);
        mgr.set_share_dir(share_dir.clone()).unwrap();
        mgr.set_port(0).ok();
        {
            let mut cfg = mgr.inner.config.lock().unwrap();
            cfg.port = 0;
        }
        let status = mgr.start().unwrap();
        assert!(status.running);
        let port = status.bound_port;
        assert!(port > 0);

        let (code, _, body) = http_raw(port, b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&body).contains("Raesir LAN Share"));

        let payload = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let req = format!(
            "POST /api/upload?target=share&name=Kirby%20%5Bv0%5D.nsp HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        let mut raw = req.into_bytes();
        raw.extend_from_slice(payload);
        let (code, _, body) = http_raw(port, &raw);
        assert_eq!(code, 200, "upload body: {}", String::from_utf8_lossy(&body));
        assert!(share_dir.join("Kirby [v0].nsp").is_file());

        let (code, _, body) = http_raw(
            port,
            b"GET /api/files?target=share HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 200);
        let list_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let entries = list_json["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["kind"], "switch_rom");
        assert_eq!(entries[0]["clean_title"], "Kirby");

        let (code, _, dl_body) = http_raw(
            port,
            b"GET /files/share/Kirby%20%5Bv0%5D.nsp?download=1 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 200);
        assert_eq!(dl_body, payload);

        let (code, head, range_body) = http_raw(
            port,
            b"GET /files/share/Kirby%20%5Bv0%5D.nsp HTTP/1.1\r\nHost: localhost\r\nRange: bytes=10-15\r\n\r\n",
        );
        assert_eq!(code, 206);
        assert!(head.contains("Content-Range: bytes 10-15/36"));
        assert_eq!(range_body, b"abcdef");

        let (code, _, _) = http_raw(
            port,
            b"GET /files/share/..%2F..%2Fetc%2Fpasswd HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(code, 400);

        let boundary = "----RaesirBoundary";
        let mp_body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"note.txt\"\r\nContent-Type: text/plain\r\n\r\nhello multipart\r\n--{boundary}--\r\n"
        );
        let mp_req = format!(
            "POST /api/upload?target=share HTTP/1.1\r\nHost: localhost\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n{mp_body}",
            mp_body.len()
        );
        let (code, _, _) = http_raw(port, mp_req.as_bytes());
        assert_eq!(code, 200);
        assert_eq!(fs::read_to_string(share_dir.join("note.txt")).unwrap(), "hello multipart");

        let snip_body = r#"{"label":"Launch","text":"-f -g /home/deck/game.nsp"}"#;
        let snip_req = format!(
            "POST /api/snippets HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{snip_body}",
            snip_body.len()
        );
        let (code, _, body) = http_raw(port, snip_req.as_bytes());
        assert_eq!(code, 200);
        let snip: ShareSnippet = serde_json::from_slice(&body).unwrap();
        assert_eq!(snip.label, "Launch");

        let del_req = format!(
            "DELETE /api/snippets/{} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            snip.id
        );
        let (code, _, _) = http_raw(port, del_req.as_bytes());
        assert_eq!(code, 200);
        assert!(mgr.status().snippets.is_empty());

        let diag = b"=== CEMU LOG ===\nOK";
        let mut diag_req = format!(
            "POST /__diag HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            diag.len()
        )
        .into_bytes();
        diag_req.extend_from_slice(diag);
        let (code, _, body) = http_raw(port, &diag_req);
        assert_eq!(code, 200);
        assert_eq!(body, b"DIAG RECEIVED OK\n");

        mgr.stop();
        assert!(!mgr.status().running);
    }

    #[test]
    fn exec_modes_pin_and_approval_flow() {
        assert!(exec::detect_root_intent("sudo systemctl restart sshd"));
        assert!(exec::detect_root_intent("echo hi && pkexec id"));
        assert!(!exec::detect_root_intent("echo sudo_not_cmd"));
        assert!(!exec::detect_root_intent("ls -la ~/Games"));

        assert_eq!(exec::should_auto_run(ExecMode::ManualApprove, false), Ok(false));
        assert_eq!(exec::should_auto_run(ExecMode::ManualApprove, true), Ok(false));
        assert_eq!(exec::should_auto_run(ExecMode::ApproveRoot, false), Ok(true));
        assert_eq!(exec::should_auto_run(ExecMode::ApproveRoot, true), Ok(false));
        assert_eq!(exec::should_auto_run(ExecMode::UserspaceOnly, false), Ok(true));
        assert!(exec::should_auto_run(ExecMode::UserspaceOnly, true).is_err());
        assert_eq!(exec::should_auto_run(ExecMode::AutoApprove, true), Ok(true));

        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::new_with_autostart(dir.path().to_path_buf(), false);
        {
            let mut cfg = mgr.inner.config.lock().unwrap();
            cfg.port = 0;
        }
        let status = mgr.start().unwrap();
        let port = status.bound_port;
        let pin = status.session_pin.clone();
        assert_eq!(pin.len(), 6);

        let body = r#"{"command":"echo raesir_ok","as_root":false}"#;
        let bad_req = format!(
            "POST /api/exec HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (code, _, _) = http_raw(port, bad_req.as_bytes());
        assert_eq!(code, 401);

        let csrf_req = format!(
            "POST /api/exec HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nX-Raesir-Pin: {pin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (code, _, _) = http_raw(port, csrf_req.as_bytes());
        assert_eq!(code, 403);

        let ok_req = format!(
            "POST /api/exec HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Raesir-Pin: {pin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (code, _, resp) = http_raw(port, ok_req.as_bytes());
        assert_eq!(code, 202);
        let job: serde_json::Value = serde_json::from_slice(&resp).unwrap();
        assert_eq!(job["state"], "pending_approval");
        let job_id = job["id"].as_str().unwrap().to_owned();
        assert_eq!(mgr.pending_commands().len(), 1);

        assert!(mgr.approve_command(&job_id));
        let mut finished = None;
        for _ in 0..40 {
            let poll_req = format!(
                "GET /api/exec/{job_id} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Raesir-Pin: {pin}\r\n\r\n"
            );
            let (c, _, b) = http_raw(port, poll_req.as_bytes());
            assert_eq!(c, 200);
            let j: serde_json::Value = serde_json::from_slice(&b).unwrap();
            if j["state"] == "completed" {
                finished = Some(j);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(25));
        }
        let finished = finished.expect("command should complete after approval");
        assert_eq!(finished["exit_code"], 0);
        assert!(finished["stdout"].as_str().unwrap().contains("raesir_ok"));

        mgr.set_exec_mode(ExecMode::UserspaceOnly).unwrap();
        let root_body = r#"{"command":"id","as_root":true}"#;
        let root_req = format!(
            "POST /api/exec HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Raesir-Pin: {pin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{root_body}",
            root_body.len()
        );
        let (code, _, resp) = http_raw(port, root_req.as_bytes());
        assert_eq!(code, 403);
        let blocked: serde_json::Value = serde_json::from_slice(&resp).unwrap();
        assert_eq!(blocked["state"], "blocked");

        mgr.stop();

        // Session-only prevents autostart when Manager is recreated.
        let reopened = Manager::new_with_autostart(dir.path().to_path_buf(), true);
        assert!(!reopened.status().running);
        assert!(reopened.status().session_only);
    }

    #[test]
    fn ssh_keys_are_added_only_after_approval_in_every_exec_mode() {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let mgr = Manager::with_ssh_home(
            dir.path().to_path_buf(),
            Some(home.path().to_path_buf()),
            false,
        );
        mgr.inner.config.lock().unwrap().port = 0;
        let status = mgr.start().unwrap();
        let authorized_keys = home.path().join(".ssh/authorized_keys");
        let request_key = |key: &str| {
            let body = serde_json::json!({ "public_key": key }).to_string();
            let request = format!(
                "POST /api/ssh/authorize-key HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Raesir-Pin: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                status.bound_port,
                status.session_pin,
                body.len()
            );
            let (code, _, response) = http_raw(status.bound_port, request.as_bytes());
            let job: serde_json::Value = serde_json::from_slice(&response).unwrap();
            (code, job)
        };
        let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGDqy8WOF5bOKXpOLzsJUA62dSA787Y0QDdgQEp5zJsy pc";

        assert_eq!(request_key("not a key").0, 400);
        assert!(mgr.pending_commands().is_empty());

        for mode in ExecMode::ALL {
            mgr.set_exec_mode(mode).unwrap();
            let (code, job) = request_key(key);
            assert_eq!(code, 202);
            assert_eq!(job["state"], "pending_approval");
            assert_eq!(mgr.pending_commands()[0].kind, JobKind::SshKey);
            assert!(mgr.deny_command(job["id"].as_str().unwrap()));
            assert!(!mgr.approve_command(job["id"].as_str().unwrap()));
            assert!(!authorized_keys.exists());
        }

        let (_, job) = request_key(key);
        let id = job["id"].as_str().unwrap();
        request_key(key);
        assert_eq!(mgr.pending_commands()[0].id, id);
        assert!(mgr.approve_command(id));
        let finished = (0..40)
            .find_map(|_| {
                thread::sleep(std::time::Duration::from_millis(25));
                let job = mgr.inner.jobs.lock().unwrap().get(id).unwrap();
                (job.state != CommandState::Running).then_some(job)
            })
            .expect("key should be added after approval");
        assert_eq!(finished.state, CommandState::Completed);
        assert_eq!(
            fs::read_to_string(&authorized_keys).unwrap().trim_end(),
            key
        );
    }

    #[test]
    fn ssh_key_validation_and_authorization() {
        let dir = tempfile::tempdir().unwrap();
        assert!(exec::authorize_ssh_key_in(dir.path(), "not a key").is_err());
        assert!(exec::authorize_ssh_key_in(dir.path(), "ssh-ed25519 AAAA\nevil").is_err());
        let valid = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGDqy8WOF5bOKXpOLzsJUA62dSA787Y0QDdgQEp5zJsy kitkat@pc";
        let (added, total) = exec::authorize_ssh_key_in(dir.path(), valid).unwrap();
        assert!(added);
        assert_eq!(total, 1);
        let (added_again, total_again) = exec::authorize_ssh_key_in(dir.path(), valid).unwrap();
        assert!(!added_again);
        assert_eq!(total_again, 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join(".ssh/authorized_keys"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
