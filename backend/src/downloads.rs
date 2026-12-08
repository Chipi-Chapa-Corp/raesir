//! Managed transfers through installed clients. No account credentials are copied.
use crate::{
    model::*,
    steam_control::{Operation, Phase, Progress},
    storage,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    hash::{Hash, Hasher},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

mod worker;
pub use worker::run as run_worker;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub key: String,
    pub operation: Operation,
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub completion: Completion,
    pub version: String,
    #[serde(default)]
    pub previous_version: Option<String>,
    #[serde(default)]
    pub game_dir: Option<PathBuf>,
    #[serde(default)]
    pub game_lock: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Completion {
    Legendary { profile: PathBuf, app: String },
    Gog {
        data: PathBuf,
        app_name: String,
        install_dir: PathBuf,
        platform: String,
        language: String,
        version_etag: String,
        build_id: String,
    },
    Ferestre { record: PathBuf },
    FerestreRuntime { state: PathBuf, cache: PathBuf },
}

impl Completion {
    fn is_ferestre_game(&self) -> bool {
        matches!(self, Self::Ferestre { .. })
    }

    fn revision(&self) -> Option<String> {
        match self {
            Self::Legendary { profile, app } => read_json(&profile.join("installed.json"))?
                .get(app)?["version"]
                .as_str()
                .map(str::to_owned),
            Self::Gog { data, app_name, .. } => crate::gog::get_installed(data, app_name)
                .map(|i| i.version)
                .filter(|v| !v.is_empty()),
            Self::Ferestre { record } => read_json(record)?["package_version"]
                .as_str()
                .map(str::to_owned),
            Self::FerestreRuntime { .. } => None,
        }
    }

    fn committed(&self, expected: &str, before: Option<&str>) -> bool {
        if self.installed(expected) {
            return true;
        }
        // Legendary can refresh its manifest after the queued request was
        // created. Accept that revision only if it changed and its own refreshed
        // asset catalog confirms it; an unchanged old install is not success.
        let Self::Legendary { profile, app } = self else {
            return false;
        };
        if before.is_none() {
            return false;
        }
        let Some(actual) = self
            .revision()
            .filter(|v| !v.is_empty() && Some(v.as_str()) != before)
        else {
            return false;
        };
        let Some(current) =
            read_json(&profile.join("installed.json")).and_then(|v| v.get(app).cloned())
        else {
            return false;
        };
        let platform = current["platform"].as_str().unwrap_or("Windows");
        let latest = read_json(&profile.join("assets.json")).is_some_and(|assets| {
            assets[platform].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["app_name"].as_str().or_else(|| row["appName"].as_str())
                        == Some(app.as_str())
                        && row["build_version"]
                            .as_str()
                            .or_else(|| row["buildVersion"].as_str())
                            == Some(actual.as_str())
                })
            })
        });
        latest && self.installed(&actual)
    }

    pub fn directory(&self) -> Option<PathBuf> {
        match self {
            Self::Legendary { profile, app } => read_json(&profile.join("installed.json"))
                .and_then(|v| v.get(app).cloned())
                .and_then(|v| v["install_path"].as_str().map(PathBuf::from)),
            Self::Gog {
                data,
                app_name,
                install_dir,
                ..
            } => crate::gog::get_installed(data, app_name)
                .map(|i| PathBuf::from(i.install_path))
                .or_else(|| Some(install_dir.clone())),
            Self::Ferestre { record } => {
                read_json(record).and_then(|v| v["dir"].as_str().map(PathBuf::from))
            }
            Self::FerestreRuntime { .. } => None,
        }
    }
    pub fn installed(&self, version: &str) -> bool {
        match self {
            Self::Legendary { profile, app } => read_json(&profile.join("installed.json"))
                .and_then(|v| v.get(app).cloned())
                .filter(|v| version.is_empty() || v["version"].as_str() == Some(version))
                .and_then(|v| v["install_path"].as_str().map(PathBuf::from))
                .is_some_and(|p| p.is_dir()),
            Self::Gog { install_dir, .. } => install_dir.is_dir(),
            Self::Ferestre { record } => read_json(record)
                .filter(|v| version.is_empty() || v["package_version"].as_str() == Some(version))
                .and_then(|v| v["dir"].as_str().map(PathBuf::from))
                .is_some_and(|p| p.join(".xodus-streaming.msixvc").is_file()),
            Self::FerestreRuntime { state, .. } => {
                crate::ferestre::managed_runtime_version_installed(state, version)
            }
        }
    }

    fn is_runtime(&self) -> bool {
        matches!(self, Self::FerestreRuntime { .. })
    }
}

pub struct Manager {
    root: PathBuf,
    started: SystemTime,
    checking: Mutex<Option<Instant>>,
    starting: Mutex<()>,
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    let bytes = crate::util::read_limited(fs::File::open(path).ok()?, 8 * 1024 * 1024).ok()??;
    serde_json::from_slice(&bytes).ok()
}

impl Manager {
    pub fn new(data: &Path) -> Self {
        let manager = Self {
            root: data.join("downloads"),
            started: SystemTime::now(),
            checking: Mutex::new(None),
            starting: Mutex::new(()),
        };
        for row in fs::read_dir(&manager.root).into_iter().flatten().flatten() {
            let dir = row.path();
            if let Some(progress) = read_progress(&dir)
                && progress.phase == Phase::Failed
                && manager.from_previous_session(&dir)
            {
                remove_failure(&dir, &progress);
            }
        }
        manager
    }

    fn directory(&self, key: &str) -> PathBuf {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hash);
        self.root.join(format!("{:016x}", hash.finish()))
    }

    pub fn request(&self, key: &str) -> Option<Request> {
        serde_json::from_value(read_json(&self.directory(key).join("request.json"))?).ok()
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn with_idle_ferestre_cli<T>(
        &self,
        change: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        if self.snapshot().iter().any(|(key, progress)| {
            (key.starts_with("xbox:") || key == crate::ferestre::RUNTIME_JOB)
                && progress.active()
        }) {
            return Err("Finish any Xbox downloads before changing the Xbox CLI.".into());
        }
        change()
    }

    fn from_previous_session(&self, dir: &Path) -> bool {
        fs::metadata(dir.join("progress.json"))
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified < self.started)
    }

    pub fn dismiss_failed(&self, seen: &HashMap<String, Progress>) {
        let _starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        for (key, progress) in seen {
            remove_failure(&self.directory(key), progress);
        }
    }

    pub fn snapshot(&self) -> HashMap<String, Progress> {
        let mut result = HashMap::new();
        for row in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let dir = row.path();
            let Some(mut progress) = read_progress(&dir) else {
                continue;
            };
            if progress.phase == Phase::Failed && self.from_previous_session(&dir) {
                continue;
            }
            let Some(request) = read_json(&dir.join("request.json"))
                .and_then(|v| serde_json::from_value::<Request>(v).ok())
            else {
                continue;
            };
            if progress.phase == Phase::Available && ferestre_cli_missing(&request) {
                continue;
            }
            if request.completion.is_ferestre_game()
                && progress.phase == Phase::Failed
                && progress.detail.as_deref() == Some(crate::ferestre::CONSOLE_ONLY_MESSAGE)
            {
                continue;
            }
            // The owning client can finish an available update outside Raesir.
            if progress.phase == Phase::Available
                && request
                    .completion
                    .committed(&request.version, request.previous_version.as_deref())
            {
                progress.phase = Phase::Complete;
                progress.percent = Some(100);
                progress.detail = None;
            }
            // A worker owns this lock for the complete transfer. An interrupted
            // worker leaves a resumable job, never an endlessly spinning card.
            if progress.active()
                && !matches!(progress.phase, Phase::Queued | Phase::Paused)
                && !worker::busy(&dir)
            {
                let fresh = fs::metadata(dir.join("progress.json"))
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d < Duration::from_secs(15));
                if !fresh {
                    if request.completion.is_runtime() {
                        progress.phase = Phase::Failed;
                        progress.detail = Some("Xbox runtime installation interrupted".into());
                    } else {
                        progress.phase = Phase::Paused;
                        progress.detail = Some("Download interrupted · Resume".into());
                    }
                }
            }
            // An adopted worker may still be writing the older progress schema.
            if progress.phase == Phase::Downloading && progress.downloaded_bytes.is_none() {
                worker::recover_transfer_counters(&dir, &request.completion, &mut progress);
            }
            result.insert(request.key, progress);
        }
        result
    }

    pub fn available(&self, mut request: Request) -> Result<(), String> {
        let dir = self.directory(&request.key);
        let current = read_json(&dir.join("progress.json"))
            .and_then(|v| serde_json::from_value::<Progress>(v).ok());
        if current.as_ref().is_some_and(|p| p.active()) {
            return Ok(());
        }
        if self.request(&request.key).is_some_and(|old| {
            old.version == request.version
                && old.completion == request.completion
                && old.program == request.program
        }) && current.is_some()
        {
            return Ok(());
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        request.previous_version = request.completion.revision();
        storage::write_json(&dir.join("request.json"), &request)?;
        let mut progress = Progress::starting(request.operation);
        progress.phase = Phase::Available;
        storage::write_json(&dir.join("progress.json"), &progress)
    }

    pub fn start(&self, mut request: Request) -> Result<(), String> {
        if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
            return Err("Downloads are disabled in this diagnostic profile".into());
        }
        let dir = self.directory(&request.key);
        let _starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        if ferestre_cli_missing(&request) {
            return Err("The Xbox CLI is unavailable. Set up Xbox support and retry.".into());
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if worker::busy(&dir) {
            if request.completion.is_runtime() {
                return Ok(());
            }
            drop(_starting);
            return self.control(&request.key, true);
        }
        let occupied = self.snapshot().into_iter().any(|(key, p)| {
            key != request.key
                && occupies_queue(&p)
                && self
                    .request(&key)
                    .is_some_and(|other| queue_group(&other) == queue_group(&request))
        });
        if occupied || client_busy(&request) {
            storage::write_json(&dir.join("request.json"), &request)?;
            let mut progress = Progress::starting(request.operation);
            progress.phase = Phase::Queued;
            progress.detail = Some("Waiting for another client download".into());
            return storage::write_json(&dir.join("progress.json"), &progress);
        }
        if request.operation == Operation::Install
            && request.completion.is_ferestre_game()
            && let Some(id) = request.key.strip_prefix("xbox:")
            && let Some(reason) = crate::ferestre::install_blocker(id)
        {
            let mut progress = Progress::starting(request.operation);
            progress.phase = Phase::Failed;
            progress.controllable = false;
            progress.detail = Some(reason.into());
            storage::write_json(&dir.join("request.json"), &request)?;
            storage::write_json(&dir.join("progress.json"), &progress)?;
            return Err(reason.into());
        }
        request.game_dir = request.completion.directory();
        if request.previous_version.is_none() {
            request.previous_version = request.completion.revision();
        }
        request.game_lock = request
            .game_dir
            .as_ref()
            .map(|dir| crate::mods::download_lock_path(dir));
        if Path::new("/.flatpak-info").is_file() && request.program.starts_with("/app/bin/") {
            request.program = Path::new(&request.program)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
        }
        storage::write_json(&dir.join("request.json"), &request)?;
        let mut progress = Progress::starting(request.operation);
        progress.controllable =
            !request.completion.is_runtime() && !request.completion.is_ferestre_game();
        if request.completion.is_runtime() {
            progress.detail = Some("Checking the Xbox runtime release…".into());
        } else if request.completion.is_ferestre_game() {
            progress.detail = Some("Checking the Xbox license and package…".into());
        }
        storage::write_json(&dir.join("progress.json"), &progress)?;
        let _ = fs::remove_file(dir.join("control.json"));
        let mut command = if cfg!(target_os = "linux") && Path::new("/.flatpak-info").is_file() {
            let script = self.root.join("host-worker.py");
            fs::write(&script, include_str!("downloads/host_worker.py"))
                .map_err(|e| e.to_string())?;
            let mut c = Command::new("flatpak-spawn");
            c.args(["--host", "python3"]).arg(script).arg(&dir);
            c
        } else {
            let mut c = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
            c.arg("--download-worker").arg(&dir);
            c
        };
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = match command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => {
                let mut progress = Progress::starting(request.operation);
                progress.phase = Phase::Failed;
                progress.detail = Some("Could not start the game download worker".into());
                storage::write_json(&dir.join("progress.json"), &progress)?;
                return Err("Could not start the game download worker".into());
            }
        };
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    pub fn control(&self, key: &str, resume: bool) -> Result<(), String> {
        let request = self.request(key).ok_or("Download is no longer available")?;
        if request.completion.is_runtime() {
            return Err("Use the Xbox library to retry the runtime installation".into());
        }
        let dir = self.directory(key);
        if !worker::busy(&dir) {
            if resume {
                return self.start(request);
            }
            let current = self.snapshot().remove(key);
            if current.is_some_and(|p| p.phase == Phase::Queued) {
                let mut progress = Progress::starting(request.operation);
                progress.phase = Phase::Paused;
                return storage::write_json(&dir.join("progress.json"), &progress);
            }
        }
        let _starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        if resume {
            let group = queue_group(&request);
            let blockers: Vec<(String, Progress)> = self
                .snapshot()
                .into_iter()
                .filter(|(other_key, p)| {
                    other_key != key
                        && occupies_queue(p)
                        && self
                            .request(other_key)
                            .is_some_and(|other| queue_group(&other) == group)
                })
                .collect();
            if blockers.iter().any(|(_, p)| !p.controllable) {
                return Err(
                    "Wait for the current download to finish before resuming this one.".into(),
                );
            }
            for (other_key, _) in blockers {
                write_control(&self.directory(&other_key), false)?;
            }
        }
        write_control(&dir, resume)
    }

    pub fn finish(&self) {
        for (key, progress) in self.snapshot() {
            if progress.phase == Phase::Complete {
                let _ = fs::remove_file(self.directory(&key).join("progress.json"));
                let _ = fs::remove_file(self.directory(&key).join("output.log"));
            }
        }
    }

    pub fn advance_queue(&self) {
        let mut groups = std::collections::HashSet::new();
        for (key, progress) in self.snapshot() {
            if progress.phase == Phase::Queued
                && !worker::busy(&self.directory(&key))
                && let Some(request) = self.request(&key)
                && groups.insert(queue_group(&request))
            {
                let _ = self.start(request);
            }
        }
    }

    pub fn check_updates(&self, report: &Report, force: bool) -> Vec<String> {
        let mut checking = self.checking.lock().unwrap_or_else(|e| e.into_inner());
        if !force && checking.is_some_and(|t| t.elapsed() < Duration::from_secs(15 * 60)) {
            return vec![];
        }
        *checking = Some(Instant::now());
        drop(checking);
        let mut errors = vec![];
        if let Some(binary) = crate::epic_online::binary() {
            for source in report
                .epic
                .sources
                .iter()
                .filter(|s| s.local && s.kind == "legendary")
            {
                let mut command = client_command(&binary.to_string_lossy());
                command
                    .args(["list-installed", "--check-updates", "--json"])
                    .env("LEGENDARY_CONFIG_PATH", &source.path);
                if let Err(e) = query(command) {
                    errors.push(format!("Epic update check: {e}"));
                    continue;
                }
                for game in report.catalog.iter().filter(|g| g.store == "epic") {
                    if let Some(request) = legendary_request(report, game, Operation::Update)
                        && request.env.get("LEGENDARY_CONFIG_PATH") == Some(&source.path)
                    {
                        let _ = self.available(request);
                    }
                }
            }
        }
        if report
            .catalog
            .iter()
            .any(|game| game.client == "Ferestre" && crate::catalog::local(&game.installations))
            && let Some(client) = crate::ferestre::Client::discover()
        {
            let mut command = client_command(&client.program);
            command.args(["--json", "updates"]);
            match query(command) {
                Ok(value) => {
                    for row in value["updates"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|r| r["update_available"].as_bool() == Some(true))
                    {
                        if let Some(game) = report.catalog.iter().find(|g| {
                            g.store == "xbox" && row["product_id"].as_str() == Some(g.id.as_str())
                        }) && let Some(mut request) = ferestre_request(game, Operation::Update)
                        {
                            request.version =
                                row["available_version"].as_str().unwrap_or("").into();
                            let _ = self.available(request);
                        }
                    }
                }
                Err(e) => errors.push(format!("Xbox update check: {e}")),
            }
        }
        if let Some(data_dir) = self.root.parent()
            && crate::gog::is_logged_in(data_dir)
        {
            match crate::gog::check_updates(data_dir, None) {
                Ok(ids) => {
                    for id in ids {
                        if let Some(game) = report
                            .catalog
                            .iter()
                            .find(|g| g.store == "gog" && g.id == id)
                            && let Some(request) =
                                gog_request(data_dir, game, Operation::Update, None)
                        {
                            let _ = self.available(request);
                        }
                    }
                }
                Err(e) => errors.push(format!("GOG update check: {e}")),
            }
        }
        errors
    }
}

fn read_progress(dir: &Path) -> Option<Progress> {
    serde_json::from_value(read_json(&dir.join("progress.json"))?).ok()
}

fn ferestre_cli_missing(request: &Request) -> bool {
    let program = Path::new(&request.program);
    request.completion.is_ferestre_game() && program.is_absolute() && !program.is_file()
}

fn remove_failure(dir: &Path, expected: &Progress) {
    if expected.phase != Phase::Failed || read_progress(dir).as_ref() != Some(expected) {
        return;
    }
    let Ok(lease) = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("worker.lock"))
    else {
        return;
    };
    if lease.try_lock().is_ok() && read_progress(dir).as_ref() == Some(expected) {
        let _ = fs::remove_file(dir.join("progress.json"));
    }
}

fn occupies_queue(progress: &Progress) -> bool {
    progress.active() && !matches!(progress.phase, Phase::Queued | Phase::Paused)
}

fn write_control(dir: &Path, resume: bool) -> Result<(), String> {
    storage::write_json(
        &dir.join("control.json"),
        &serde_json::json!({
            "resume": resume,
            "generation": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        }),
    )
}

fn queue_group(request: &Request) -> String {
    match &request.completion {
        Completion::Legendary { profile, .. } => format!("legendary:{}", profile.display()),
        Completion::Gog { .. } => "gog".into(),
        Completion::Ferestre { .. } => "ferestre".into(),
        Completion::FerestreRuntime { .. } => "ferestre-runtime".into(),
    }
}

fn client_busy(request: &Request) -> bool {
    match &request.completion {
        Completion::Legendary { profile, .. } => fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(profile.join("installed.json.lock"))
            .is_ok_and(|file| file.try_lock().is_err()),
        Completion::Gog { .. }
        | Completion::Ferestre { .. }
        | Completion::FerestreRuntime { .. } => false,
    }
}

fn client_command(program: &str) -> Command {
    if cfg!(target_os = "linux") && Path::new("/.flatpak-info").is_file() {
        let program = program.strip_prefix("/app/bin/").unwrap_or(program);
        let mut c = Command::new("flatpak-spawn");
        c.args(["--host", program]);
        c
    } else {
        Command::new(program)
    }
}

fn query(mut command: Command) -> Result<serde_json::Value, String> {
    // Files avoid blocked pipes; no auth output is exposed to the UI.
    let out = tempfile::tempfile().map_err(|e| e.to_string())?;
    let mut reader = out.try_clone().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The installed client helper could not start")?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Client update check timed out".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        return Err("Sign in to the game client and retry".into());
    }
    reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    serde_json::from_reader(reader.take(8 * 1024 * 1024))
        .map_err(|_| "Client returned invalid update metadata".into())
}

pub fn install_request(report: &Report, game: &LibraryGame) -> Option<Request> {
    if !game.in_library || crate::catalog::local(&game.installations) {
        return None;
    }
    legendary_request(report, game, Operation::Install)
        .or_else(|| ferestre_request(game, Operation::Install))
}

fn legendary_request(report: &Report, game: &LibraryGame, operation: Operation) -> Option<Request> {
    if game.store != "epic" {
        return None;
    }
    let program = crate::epic_online::binary()?.to_string_lossy().into_owned();
    legendary_plan(report, game, operation, program)
}

fn legendary_plan(
    report: &Report,
    game: &LibraryGame,
    operation: Operation,
    program: String,
) -> Option<Request> {
    if game.store != "epic" || !game.in_library {
        return None;
    }
    let profile = report.epic.sources.iter().find(|s| {
        s.local
            && s.kind == "legendary"
            && (game
                .installations
                .iter()
                .any(|i| i.os == Os::host() && i.library == s.path)
                || operation == Operation::Install
                    && report
                        .epic
                        .games
                        .iter()
                        .any(|g| g.app_name == game.id && g.library_sources.contains(&s.path)))
    })?;
    let path = Path::new(&profile.path);
    let mut version = String::new();
    if operation == Operation::Update {
        let installed = read_json(&path.join("installed.json"))?;
        let current = installed.get(&game.id)?;
        let platform = current["platform"].as_str().unwrap_or("Windows");
        let assets = read_json(&path.join("assets.json"))?;
        let latest = assets[platform]
            .as_array()?
            .iter()
            .find(|a| a["app_name"].as_str().or_else(|| a["appName"].as_str()) == Some(&game.id))?;
        version = latest["build_version"]
            .as_str()
            .or_else(|| latest["buildVersion"].as_str())?
            .into();
        if version.is_empty()
            || current["version"].as_str() == Some(&version)
            || !crate::catalog::local(&game.installations)
        {
            return None;
        }
    }
    Some(Request {
        key: game.key.clone(),
        operation,
        program,
        args: vec![
            "-y".into(),
            "install".into(),
            "--skip-dlcs".into(),
            "--".into(),
            game.id.clone(),
        ],
        env: BTreeMap::from([("LEGENDARY_CONFIG_PATH".into(), profile.path.clone())]),
        completion: Completion::Legendary {
            profile: path.into(),
            app: game.id.clone(),
        },
        version,
        previous_version: None,
        game_dir: None,
        game_lock: None,
    })
}

fn ferestre_request(game: &LibraryGame, operation: Operation) -> Option<Request> {
    let ferestre_game = match operation {
        Operation::Install => game
            .install
            .as_ref()
            .is_some_and(|a| a.client == "Ferestre"),
        Operation::Update => game.client == "Ferestre",
        _ => false,
    };
    if game.store != "xbox"
        || !ferestre_game
        || game.id.len() != 12
        || !game.id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    let client = crate::ferestre::Client::discover()?;
    let state = crate::ferestre::state_dir(&crate::platform::home()?);
    Some(Request {
        key: game.key.clone(),
        operation,
        program: client.program,
        args: vec!["install".into(), game.id.clone()],
        env: BTreeMap::new(),
        completion: Completion::Ferestre {
            record: state
                .join("installed")
                .join(format!("{}.json", game.id.to_ascii_uppercase())),
        },
        version: String::new(),
        previous_version: None,
        game_dir: None,
        game_lock: None,
    })
}

pub fn gog_request(
    data_dir: &Path,
    game: &LibraryGame,
    operation: Operation,
    custom_gogdl: Option<&Path>,
) -> Option<Request> {
    if game.store != "gog" || !crate::gog::is_logged_in(data_dir) {
        return None;
    }
    let gogdl = crate::gog::tools::Gogdl::locate(data_dir, custom_gogdl).ok()?;
    let support = gogdl.support_dir(&game.id);
    let (verb, platform, base_dir, install_dir, language, dlcs, version, version_etag, build_id) =
        match operation {
            Operation::Install => {
                let library = crate::gog::load_library(data_dir);
                let lib_entry = library.iter().find(|g| g.app_name == game.id);
                let platform = if cfg!(target_os = "linux")
                    && lib_entry.is_some_and(|e| e.is_linux_native)
                {
                    "linux"
                } else {
                    "windows"
                };
                let info = crate::gog::fetch_install_info(&gogdl, &game.id, platform).ok();
                let base = crate::gog::default_install_dir(data_dir);
                let folder = info
                    .as_ref()
                    .map(|i| i.folder_name.as_str())
                    .filter(|f| !f.is_empty())
                    .unwrap_or(&game.id);
                let dir = base.join(folder);
                let _ = fs::remove_file(gogdl.manifest_file(&game.id));
                (
                    "download",
                    platform.to_owned(),
                    base,
                    dir,
                    "en-US".to_owned(),
                    Vec::new(),
                    info.as_ref()
                        .map(|i| i.version_name.clone())
                        .unwrap_or_default(),
                    info.as_ref()
                        .map(|i| i.version_etag.clone())
                        .unwrap_or_default(),
                    info.as_ref()
                        .map(|i| i.build_id.clone())
                        .unwrap_or_default(),
                )
            }
            Operation::Update => {
                let installed = crate::gog::get_installed(data_dir, &game.id)?;
                if installed.from_galaxy {
                    return None;
                }
                let platform = if installed.platform.is_empty() {
                    "windows".to_owned()
                } else {
                    installed.platform.clone()
                };
                let info = crate::gog::fetch_install_info(&gogdl, &game.id, &platform).ok();
                let dir = PathBuf::from(&installed.install_path);
                (
                    "update",
                    platform,
                    dir.clone(),
                    dir,
                    if installed.language.is_empty() {
                        "en-US".to_owned()
                    } else {
                        installed.language.clone()
                    },
                    installed.installed_dlcs,
                    info.as_ref()
                        .map(|i| i.version_name.clone())
                        .unwrap_or(installed.version),
                    info.as_ref()
                        .map(|i| i.version_etag.clone())
                        .unwrap_or(installed.version_etag),
                    info.as_ref()
                        .map(|i| i.build_id.clone())
                        .unwrap_or(installed.build_id),
                )
            }
            Operation::Uninstall | Operation::Move | Operation::Verify => return None,
        };
    let mut args = vec![
        "--auth-config-path".into(),
        gogdl.auth_file.to_string_lossy().into_owned(),
    ];
    args.extend(crate::gog::download_args(
        verb, &game.id, &platform, &base_dir, &support, &language, &dlcs,
    ));
    Some(Request {
        key: game.key.clone(),
        operation,
        program: gogdl.bin.to_string_lossy().into_owned(),
        args,
        env: crate::gog::prepare_install_env(data_dir),
        completion: Completion::Gog {
            data: data_dir.to_path_buf(),
            app_name: game.id.clone(),
            install_dir,
            platform,
            language,
            version_etag,
            build_id,
        },
        version,
        previous_version: None,
        game_dir: None,
        game_lock: None,
    })
}

pub fn format_bytes(bytes: u64) -> String {
    for (unit, size) in [("Gb", 1_000_000_000), ("Mb", 1_000_000), ("KB", 1_000)] {
        // Switch units before rounding to 1,000.0 of the smaller unit.
        if bytes >= size - size / 20_000 {
            return format!("{:.1} {unit}", bytes as f64 / size as f64);
        }
    }
    format!("{bytes} B")
}

fn parse_transfer_progress(line: &str) -> Option<(u8, Option<u64>)> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
        let progress = &value["progress"];
        let done = progress["done"].as_u64()?;
        let total = progress["total"].as_u64()?;
        return (total > 0 && done <= total).then(|| {
            (
                (u128::from(done) * 100 / u128::from(total)).min(99) as u8,
                Some(done),
            )
        });
    }
    let text = line.split("Progress:").nth(1)?;
    let number = text.split('%').next()?.trim().parse::<f64>().ok()?;
    (number.is_finite() && (0.0..=100.0).contains(&number))
        .then_some((number.min(99.0) as u8, None))
}

pub fn parse_progress(line: &str) -> Option<u8> {
    parse_transfer_progress(line).map(|(percent, _)| percent)
}

#[cfg(test)]
mod tests;
