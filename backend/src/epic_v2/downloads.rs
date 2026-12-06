use crate::{
    epic_v2::{self, LauncherInstall},
    model::{LibraryGame, Os, Report},
    steam_control::{Error, Operation, Phase, Progress},
    storage,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, RwLock},
    time::{Duration, Instant},
};

const API_TIMEOUT: Duration = Duration::from_secs(3);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiEndpoint {
    pub port: u16,
    pub secret: String,
    pub profile: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppTarget {
    pub sandbox_id: String,
    pub item_id: String,
    pub artifact_id: String,
    pub dir: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Job {
    target: AppTarget,
    operation_id: Option<String>,
    progress: Progress,
    paused_by_user: bool,
}

#[derive(Deserialize)]
struct ApiRecord {
    port: u16,
    #[serde(rename = "machineSecret")]
    machine_secret: String,
}

fn local_http() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(API_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Could not initialize local Epic v2 HTTP client".into())
}

fn read_api_record(profile: &Path) -> Option<ApiEndpoint> {
    let bytes = fs::read(profile.join("api.json")).ok()?;
    let record: ApiRecord = serde_json::from_slice(&bytes).ok()?;
    if record.port == 0 || record.machine_secret.trim().is_empty() {
        return None;
    }
    Some(ApiEndpoint {
        port: record.port,
        secret: record.machine_secret,
        profile: profile.to_path_buf(),
    })
}

pub fn discover_api(custom_path: Option<&Path>) -> Option<ApiEndpoint> {
    epic_v2::profile_dirs(custom_path)
        .into_iter()
        .find_map(|dir| read_api_record(&dir))
}

pub fn live_api(custom_path: Option<&Path>) -> Option<ApiEndpoint> {
    let client = local_http().ok()?;
    epic_v2::profile_dirs(custom_path)
        .into_iter()
        .filter_map(|dir| read_api_record(&dir))
        .find(|api| is_alive(&client, api))
}

fn api_get(client: &reqwest::blocking::Client, api: &ApiEndpoint, path: &str) -> Result<Value, String> {
    let url = format!("http://127.0.0.1:{}/api/v1/installation{path}", api.port);
    let response = client
        .get(url)
        .header("x-epic-machine-secret", &api.secret)
        .send()
        .map_err(|_| "Epic Games Launcher v2 is not responding".to_owned())?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err("Epic Games Launcher v2 rejected the local install request".into());
    }
    if !status.is_success() {
        return Err(format!("Epic Games Launcher v2 returned HTTP {}", status.as_u16()));
    }
    response
        .json()
        .map_err(|_| "Epic Games Launcher v2 returned invalid JSON".into())
}

fn api_post(
    client: &reqwest::blocking::Client,
    api: &ApiEndpoint,
    path: &str,
    body: Option<&Value>,
) -> Result<(u16, Value), String> {
    let url = format!("http://127.0.0.1:{}/api/v1/installation{path}", api.port);
    let mut request = client
        .post(url)
        .header("x-epic-machine-secret", &api.secret);
    if let Some(payload) = body {
        request = request.json(payload);
    }
    let response = request
        .send()
        .map_err(|_| "Epic Games Launcher v2 is not responding".to_owned())?;
    let status = response.status().as_u16();
    let text = response.text().unwrap_or_default();
    let parsed = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok((status, parsed))
}

fn api_delete(client: &reqwest::blocking::Client, api: &ApiEndpoint, path: &str) -> Result<u16, String> {
    let url = format!("http://127.0.0.1:{}/api/v1/installation{path}", api.port);
    let response = client
        .delete(url)
        .header("x-epic-machine-secret", &api.secret)
        .send()
        .map_err(|_| "Epic Games Launcher v2 is not responding".to_owned())?;
    Ok(response.status().as_u16())
}

fn is_alive(client: &reqwest::blocking::Client, api: &ApiEndpoint) -> bool {
    api_get(client, api, "/installations").is_ok()
}

pub fn ensure_api(custom_path: Option<&Path>) -> Result<ApiEndpoint, String> {
    let client = local_http()?;
    if let Some(api) = discover_api(custom_path)
        && is_alive(&client, &api)
    {
        return Ok(api);
    }
    if cfg!(target_os = "linux") {
        let (mut session, reused) = epic_v2::inspector::ensure_hidden_session_state(custom_path)?;
        if reused
            && discover_api(custom_path).is_none_or(|api| !is_alive(&client, &api))
        {
            std::thread::sleep(Duration::from_millis(400));
            if discover_api(custom_path).is_none_or(|api| !is_alive(&client, &api)) {
                session = epic_v2::inspector::restart_hidden_session(&mut session, custom_path)?;
            }
        }
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        while Instant::now() < deadline {
            session.hide_window();
            if let Some(api) = discover_api(custom_path)
                && is_alive(&client, &api)
            {
                std::thread::spawn(move || {
                    for _ in 0..8 {
                        std::thread::sleep(Duration::from_millis(300));
                        session.hide_window();
                    }
                });
                return Ok(api);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        return Err("Epic Games Launcher v2 did not become ready in time".into());
    }
    let launcher = epic_v2::discover_launcher(custom_path).ok_or(
        "Epic Games Launcher v2 is not installed. Install it from Settings -> Providers.",
    )?;
    spawn_background(&launcher)?;
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    while Instant::now() < deadline {
        if let Some(api) = discover_api(custom_path)
            && is_alive(&client, &api)
        {
            return Ok(api);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("Epic Games Launcher v2 did not become ready in time".into())
}

fn spawn_background(launcher: &LauncherInstall) -> Result<(), String> {
    let _child = epic_v2::spawn_launcher(launcher, &["--autostart"])?;
    Ok(())
}

fn sanitize_folder_name(title: &str, fallback: &str) -> String {
    let cleaned: String = title
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed
    }
}

fn default_install_dir(profile: &Path) -> PathBuf {
    if let Ok(bytes) = fs::read(profile.join("settings/app-settings.json"))
        && let Ok(settings) = serde_json::from_slice::<Value>(&bytes)
        && let Some(dir) = settings
            .get("defaultInstallDir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return PathBuf::from(dir);
    }
    crate::platform::home()
        .map(|h| h.join("Games"))
        .unwrap_or_else(|| profile.join("Games"))
}

pub fn resolve_target_in(
    profiles: &[PathBuf],
    game: &LibraryGame,
) -> Result<AppTarget, String> {
    if game.store != "epic_v2" {
        return Err("Not an Epic Games v2 title".into());
    }
    let existing_dir = game
        .installations
        .iter()
        .find(|i| i.os == Os::host() && !i.path.trim().is_empty())
        .map(|i| i.path.clone());

    for profile in profiles {
        let journal = profile.join("installations.jsonl");
        if let Ok(content) = fs::read_to_string(&journal) {
            for line in content.lines().filter(|l| !l.trim().is_empty()) {
                let Ok(row) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if row.get("artifactId").and_then(Value::as_str) != Some(game.id.as_str()) {
                    continue;
                }
                let Some(sandbox_id) = row.get("namespace").and_then(Value::as_str) else {
                    continue;
                };
                let Some(item_id) = row.get("itemId").and_then(Value::as_str) else {
                    continue;
                };
                let dir = row
                    .get("dir")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| existing_dir.clone())
                    .unwrap_or_else(|| {
                        default_install_dir(profile)
                            .join(sanitize_folder_name(&game.title, &game.id))
                            .to_string_lossy()
                            .into_owned()
                    });
                return Ok(AppTarget {
                    sandbox_id: sandbox_id.into(),
                    item_id: item_id.into(),
                    artifact_id: game.id.clone(),
                    dir,
                });
            }
        }
        let accounts = profile.join("cache/prod/account");
        for account in crate::discovery::children(&accounts) {
            let Ok(data) = crate::discovery::json(&account.join("library-cache.json")) else {
                continue;
            };
            let Some(items) = data.get("items").and_then(Value::as_array) else {
                continue;
            };
            for row in items {
                let Some(app_id) = row.get("appId") else {
                    continue;
                };
                if app_id.get("appName").and_then(Value::as_str) != Some(game.id.as_str()) {
                    continue;
                }
                let Some(sandbox_id) = app_id.get("namespaceId").and_then(Value::as_str) else {
                    continue;
                };
                let Some(item_id) = app_id.get("itemId").and_then(Value::as_str) else {
                    continue;
                };
                let dir = existing_dir.clone().unwrap_or_else(|| {
                    default_install_dir(profile)
                        .join(sanitize_folder_name(&game.title, &game.id))
                        .to_string_lossy()
                        .into_owned()
                });
                return Ok(AppTarget {
                    sandbox_id: sandbox_id.into(),
                    item_id: item_id.into(),
                    artifact_id: game.id.clone(),
                    dir,
                });
            }
        }
    }
    Err("Could not find Epic Games v2 metadata for this game. Sign in to Epic v2 and refresh first.".into())
}

fn enqueue_install(
    client: &reqwest::blocking::Client,
    api: &ApiEndpoint,
    target: &AppTarget,
) -> Result<String, String> {
    let payload = json!({
        "actions": [{
            "type": "installorupdate",
            "dir": target.dir,
            "sandboxId": target.sandbox_id,
            "itemId": target.item_id,
            "artifactId": target.artifact_id,
        }]
    });
    let (status, body) = api_post(client, api, "/operations/install", Some(&payload))?;
    if status == 202 || status == 200 {
        if let Some(op_id) = body.get("operationId").and_then(Value::as_str) {
            return Ok(op_id.to_owned());
        }
        return Err("Epic Games Launcher v2 accepted the install without an operation ID".into());
    }
    if status == 401 || status == 403 {
        return Err(Error::EpicV2SignInRequired.message().into());
    }
    if let Some(reason) = body
        .get("message")
        .or_else(|| body.get("error"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Err(format!("Epic Games Launcher v2: {reason}"));
    }
    Err(format!(
        "Epic Games Launcher v2 rejected the install request (HTTP {status})"
    ))
}

fn parse_operation(value: &Value, bucket: &str, base_operation: Operation) -> Option<(String, Option<String>, Progress)> {
    let op_id = value.get("id").and_then(Value::as_str)?.to_owned();
    let artifact_id = value
        .pointer("/request/body/actions/0/artifactId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let stats = value.pointer("/progress/bpsOngoingStats");
    let downloaded = stats
        .and_then(|s| s.get("downloadedBytes"))
        .and_then(Value::as_u64);
    let total = stats
        .and_then(|s| s.get("downloadSize"))
        .and_then(Value::as_u64)
        .filter(|t| *t > 0);
    let raw_pct = stats
        .and_then(|s| s.get("updateProgress"))
        .and_then(Value::as_f64)
        .filter(|p| *p >= 0.0);
    let percent = match (downloaded, total) {
        (Some(done), Some(all)) => Some(((done.saturating_mul(100)) / all).min(100) as u8),
        _ => raw_pct.map(|p| {
            let scaled = if p <= 1.0 { p * 100.0 } else { p };
            scaled.round().clamp(0.0, 100.0) as u8
        }),
    };
    let state = stats
        .and_then(|s| s.get("state"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    let error_code = value.get("errorCode").and_then(Value::as_str).unwrap_or("");

    let detail = match (downloaded, total) {
        (Some(done), Some(all)) => Some(format!(
            "{} / {}",
            crate::downloads::format_bytes(done),
            crate::downloads::format_bytes(all)
        )),
        _ => None,
    };

    let mut progress = Progress {
        operation: base_operation,
        phase: Phase::Starting,
        percent,
        error: None,
        controllable: true,
        detail,
        downloaded_bytes: downloaded,
        scheduled_at: None,
    };

    match bucket {
        "running" => {
            progress.phase = match state {
                "Finalizing" | "Installing" | "Verifying" | "Repairing" => Phase::Installing,
                "Downloading" => Phase::Downloading,
                _ if downloaded.is_some_and(|b| b > 0) => Phase::Downloading,
                _ => Phase::Starting,
            };
        }
        "queued" => {
            progress.phase = Phase::Queued;
        }
        "suspended" => {
            progress.phase = Phase::Paused;
        }
        "completed" => {
            if status.eq_ignore_ascii_case("Error") || state.eq_ignore_ascii_case("Failed") {
                progress.phase = Phase::Failed;
                let auth_required = error_code.eq_ignore_ascii_case("Auth");
                progress.controllable = auth_required;
                progress.error = Some(if auth_required {
                    Error::EpicV2SignInRequired
                } else if error_code.eq_ignore_ascii_case("PlatformUnavailable") {
                    Error::PlatformUnavailable
                } else if error_code.to_ascii_lowercase().contains("disk")
                    || error_code.to_ascii_lowercase().contains("space")
                {
                    Error::Disk
                } else if error_code.to_ascii_lowercase().contains("network") {
                    Error::Network
                } else {
                    Error::Rejected
                });
            } else if status.eq_ignore_ascii_case("Cancelled")
                || status.eq_ignore_ascii_case("Canceled")
            {
                progress.phase = Phase::Paused;
            } else {
                progress.phase = Phase::Complete;
                progress.percent = Some(100);
                progress.controllable = false;
            }
        }
        _ => return None,
    }
    Some((op_id, artifact_id, progress))
}

pub struct Manager {
    file: PathBuf,
    jobs: RwLock<HashMap<String, Job>>,
    runtime_progress: RwLock<Option<Progress>>,
    last_poll: Mutex<Option<Instant>>,
}

struct RuntimeProgressGuard<'a>(&'a RwLock<Option<Progress>>);

impl Drop for RuntimeProgressGuard<'_> {
    fn drop(&mut self) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn proton_runtime_progress(update: &epic_v2::inspector::ProtonInstallProgress) -> Progress {
    let label_version = update.version.as_deref().unwrap_or("Proton runtime");
    let phase_lower = update.phase.to_ascii_lowercase();
    let mut progress = Progress::starting(Operation::Install);
    progress.controllable = false;
    match phase_lower.as_str() {
        "downloading" => {
            progress.phase = Phase::Downloading;
            progress.downloaded_bytes = update.downloaded;
            progress.percent = match (update.downloaded, update.total) {
                (Some(done), Some(total)) if total > 0 => {
                    Some(((done.min(total) * 100) / total) as u8)
                }
                _ => None,
            };
            progress.detail = Some(match (update.downloaded, update.total) {
                (Some(done), Some(total)) if total > 0 => format!(
                    "Downloading {label_version} ({} / {})",
                    crate::downloads::format_bytes(done),
                    crate::downloads::format_bytes(total)
                ),
                _ => format!("Downloading {label_version}…"),
            });
        }
        "verifying" => {
            progress.phase = Phase::Installing;
            progress.percent = Some(100);
            progress.detail = Some(format!("Verifying {label_version}…"));
        }
        "extracting" => {
            progress.phase = Phase::Installing;
            progress.percent = Some(100);
            progress.detail = Some(format!("Extracting {label_version}…"));
        }
        _ => {
            progress.phase = Phase::Installing;
            progress.detail = Some(format!("Installing {label_version}…"));
        }
    }
    progress
}

impl Manager {
    pub fn new(data: &Path) -> Self {
        let file = data.join("epic-v2-downloads.json");
        let mut jobs: HashMap<String, Job> = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        jobs.retain(|_, job| job.progress.phase != Phase::Failed && job.progress.phase != Phase::Complete);
        Self {
            file,
            jobs: RwLock::new(jobs),
            runtime_progress: RwLock::new(None),
            last_poll: Mutex::new(None),
        }
    }

    fn save(&self) {
        let jobs = self.jobs.read().unwrap_or_else(|e| e.into_inner());
        let persist: HashMap<_, _> = jobs
            .iter()
            .filter(|(_, job)| job.progress.phase != Phase::Complete)
            .collect();
        let _ = storage::write_json(&self.file, &persist);
    }

    pub fn observing(&self) -> bool {
        self.runtime_progress
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(Progress::active)
            || self
                .jobs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .any(|job| job.progress.active())
    }

    pub fn snapshot(&self) -> HashMap<String, Progress> {
        let mut map: HashMap<String, Progress> = self
            .jobs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, job)| (k.clone(), job.progress.clone()))
            .collect();
        if let Some(runtime) = self
            .runtime_progress
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            map.insert(epic_v2::RUNTIME_JOB.into(), runtime);
        }
        map
    }

    pub fn launch_game(
        &self,
        game: &LibraryGame,
        custom_path: Option<&Path>,
    ) -> Result<(), String> {
        let profiles = epic_v2::profile_dirs(custom_path);
        let target = resolve_target_in(&profiles, game)?;
        match epic_v2::inspector::launch_game(
            custom_path,
            &target.sandbox_id,
            &target.item_id,
            &target.artifact_id,
        )? {
            epic_v2::inspector::LaunchOutcome::Launched => Ok(()),
            epic_v2::inspector::LaunchOutcome::ProtonRuntimeMissing(_) => {
                let mut initial = Progress::starting(Operation::Install);
                initial.controllable = false;
                initial.detail = Some("Installing Epic compatibility runtime…".into());
                *self
                    .runtime_progress
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some(initial);
                let _guard = RuntimeProgressGuard(&self.runtime_progress);
                epic_v2::inspector::install_proton_runtime(
                    custom_path,
                    &target.sandbox_id,
                    &target.item_id,
                    &target.artifact_id,
                    |update| {
                        *self
                            .runtime_progress
                            .write()
                            .unwrap_or_else(|e| e.into_inner()) =
                            Some(proton_runtime_progress(&update));
                    },
                )?;
                drop(_guard);
                match epic_v2::inspector::launch_game(
                    custom_path,
                    &target.sandbox_id,
                    &target.item_id,
                    &target.artifact_id,
                )? {
                    epic_v2::inspector::LaunchOutcome::Launched => Ok(()),
                    epic_v2::inspector::LaunchOutcome::ProtonRuntimeMissing(msg) => {
                        Err(format!("Epic Games Launcher v2: {msg}"))
                    }
                }
            }
        }
    }

    pub fn start_install(
        &self,
        game: &LibraryGame,
        operation: Operation,
        custom_path: Option<&Path>,
    ) -> Result<(), String> {
        let api = ensure_api(custom_path)?;
        let mut profiles = epic_v2::profile_dirs(custom_path);
        if !profiles.contains(&api.profile) {
            profiles.insert(0, api.profile.clone());
        }
        let target = resolve_target_in(&profiles, game)?;
        if cfg!(target_os = "linux") {
            epic_v2::inspector::install_game(
                custom_path,
                &target.sandbox_id,
                &target.item_id,
                &target.artifact_id,
                &target.dir,
            )?;
            let op_id = local_http()
                .ok()
                .and_then(|client| api_get(&client, &api, "/operations").ok())
                .and_then(|body| {
                    ["running", "queued"].into_iter().find_map(|bucket| {
                        body.get(bucket)
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .find_map(|item| {
                                let aid = item
                                    .pointer("/request/body/actions/0/artifactId")
                                    .and_then(Value::as_str)?;
                                (aid == target.artifact_id)
                                    .then(|| item.get("id").and_then(Value::as_str).map(str::to_owned))
                                    .flatten()
                            })
                    })
                });
            self.jobs
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    game.key.clone(),
                    Job {
                        target,
                        operation_id: op_id,
                        progress: Progress::starting(operation),
                        paused_by_user: false,
                    },
                );
            self.save();
            return Ok(());
        }
        self.start_install_with_api(&api, &game.key, target, operation)
    }

    fn start_install_with_api(
        &self,
        api: &ApiEndpoint,
        key: &str,
        target: AppTarget,
        operation: Operation,
    ) -> Result<(), String> {
        let client = local_http()?;
        let op_id = enqueue_install(&client, api, &target)?;
        self.jobs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                key.to_owned(),
                Job {
                    target,
                    operation_id: Some(op_id),
                    progress: Progress::starting(operation),
                    paused_by_user: false,
                },
            );
        self.save();
        Ok(())
    }

    pub fn refresh(&self, report: &Report, custom_path: Option<&Path>) {
        {
            let mut last = self.last_poll.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = *last
                && at.elapsed() < POLL_INTERVAL
            {
                return;
            }
            *last = Some(Instant::now());
        }
        let Some(api) = discover_api(custom_path) else {
            return;
        };
        let Ok(client) = local_http() else {
            return;
        };
        let Ok(body) = api_get(&client, &api, "/operations") else {
            return;
        };
        self.apply_operations_snapshot(report, &body);
    }

    fn apply_operations_snapshot(&self, report: &Report, body: &Value) {
        let mut ops = Vec::new();
        for bucket in ["running", "queued", "suspended", "completed"] {
            for item in body
                .get(bucket)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(parsed) = parse_operation(item, bucket, Operation::Install) {
                    ops.push((bucket, parsed));
                }
            }
        }
        let mut jobs = self.jobs.write().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;

        for (bucket, (op_id, artifact_id, mut progress)) in ops {
            let matched_key = jobs
                .iter()
                .find(|(_, job)| job.operation_id.as_deref() == Some(op_id.as_str()))
                .map(|(k, _)| k.clone())
                .or_else(|| {
                    artifact_id.as_deref().and_then(|aid| {
                        jobs.iter()
                            .find(|(_, job)| job.target.artifact_id == aid)
                            .map(|(k, _)| k.clone())
                    })
                })
                .or_else(|| {
                    if bucket == "completed" {
                        return None;
                    }
                    artifact_id.as_deref().and_then(|aid| {
                        report
                            .catalog
                            .iter()
                            .find(|g| g.store == "epic_v2" && g.id == aid)
                            .map(|g| g.key.clone())
                    })
                });

            let Some(key) = matched_key else {
                continue;
            };

            if let Some(existing) = jobs.get_mut(&key) {
                if bucket == "completed" && existing.operation_id.as_deref() != Some(op_id.as_str())
                {
                    continue;
                }
                progress.operation = existing.progress.operation;
                if bucket == "completed" && existing.paused_by_user && progress.phase == Phase::Paused
                {
                    existing.progress.phase = Phase::Paused;
                    existing.progress.controllable = true;
                    changed = true;
                    continue;
                }
                existing.operation_id = Some(op_id);
                if progress.phase != Phase::Paused {
                    existing.paused_by_user = false;
                }
                existing.progress = progress;
                changed = true;
            } else if let Some(aid) = artifact_id {
                let target = AppTarget {
                    sandbox_id: String::new(),
                    item_id: String::new(),
                    artifact_id: aid,
                    dir: String::new(),
                };
                jobs.insert(
                    key,
                    Job {
                        target,
                        operation_id: Some(op_id),
                        progress,
                        paused_by_user: false,
                    },
                );
                changed = true;
            }
        }

        drop(jobs);
        if changed {
            self.save();
        }
    }

    pub fn control(
        &self,
        report: &Report,
        key: &str,
        resume: bool,
        custom_path: Option<&Path>,
    ) -> Result<bool, String> {
        let existing = self
            .jobs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned();
        let Some(job) = existing else {
            return Ok(false);
        };
        let api = ensure_api(custom_path)?;
        self.control_with_api(&api, report, key, job, resume, custom_path)?;
        Ok(true)
    }

    fn control_with_api(
        &self,
        api: &ApiEndpoint,
        report: &Report,
        key: &str,
        mut job: Job,
        resume: bool,
        custom_path: Option<&Path>,
    ) -> Result<(), String> {
        let client = local_http()?;
        if !resume {
            if let Some(op_id) = job.operation_id.as_deref() {
                let status = api_delete(&client, api, &format!("/operations/{op_id}"))?;
                if status != 200 && status != 204 && status != 404 {
                    return Err(format!(
                        "Epic Games Launcher v2 could not pause the download (HTTP {status})"
                    ));
                }
            }
            job.paused_by_user = true;
            job.progress.phase = Phase::Paused;
            job.progress.controllable = true;
            job.progress.error = None;
        } else {
            if job.progress.phase == Phase::Queued
                && let Some(op_id) = job.operation_id.as_deref()
            {
                let (status, _) =
                    api_post(&client, api, &format!("/operations/{op_id}/move-to-running"), None)?;
                if status == 200 || status == 202 || status == 204 {
                    job.paused_by_user = false;
                    job.progress.phase = Phase::Starting;
                    job.progress.error = None;
                    self.jobs
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key.to_owned(), job);
                    self.save();
                    return Ok(());
                }
            }
            if (job.target.sandbox_id.is_empty() || job.target.item_id.is_empty())
                && let Some(game) = report.catalog.iter().find(|g| g.key == key)
            {
                let mut profiles = epic_v2::profile_dirs(custom_path);
                if !profiles.contains(&api.profile) {
                    profiles.insert(0, api.profile.clone());
                }
                job.target = resolve_target_in(&profiles, game)?;
            }
            let op_id = enqueue_install(&client, api, &job.target)?;
            job.operation_id = Some(op_id);
            job.paused_by_user = false;
            job.progress.phase = Phase::Starting;
            job.progress.controllable = true;
            job.progress.error = None;
        }
        self.jobs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_owned(), job);
        self.save();
        Ok(())
    }

    pub fn finish(&self) {
        let mut jobs = self.jobs.write().unwrap_or_else(|e| e.into_inner());
        let before = jobs.len();
        jobs.retain(|_, job| job.progress.phase != Phase::Complete);
        let changed = jobs.len() != before;
        drop(jobs);
        if changed {
            self.save();
        }
    }

    pub fn dismiss_failed(&self, seen: &HashMap<String, Progress>) {
        let mut jobs = self.jobs.write().unwrap_or_else(|e| e.into_inner());
        let before = jobs.len();
        jobs.retain(|key, job| {
            !(job.progress.phase == Phase::Failed
                && seen.get(key).is_some_and(|p| p.phase == Phase::Failed))
        });
        let changed = jobs.len() != before;
        drop(jobs);
        if changed {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex as StdMutex},
        thread,
    };

    fn spawn_mock_api(
        responses: Vec<(&'static str, String)>,
    ) -> (u16, Arc<StdMutex<Vec<String>>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen);
        let handle = thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                seen_clone.lock().unwrap().push(req);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (port, seen, handle)
    }

    #[test]
    fn install_poll_pause_resume_and_auth_error_flow() {
        let (port, seen, server) = spawn_mock_api(vec![
            ("202 Accepted", r#"{"operationId":"OP1"}"#.into()),
            ("204 No Content", String::new()),
            ("202 Accepted", r#"{"operationId":"OP2"}"#.into()),
        ]);
        let data = tempfile::tempdir().unwrap();
        let api = ApiEndpoint {
            port,
            secret: "test-secret".into(),
            profile: data.path().to_path_buf(),
        };
        let manager = Manager::new(data.path());
        let target = AppTarget {
            sandbox_id: "ns".into(),
            item_id: "item".into(),
            artifact_id: "app".into(),
            dir: "/tmp/games/App".into(),
        };
        manager
            .start_install_with_api(&api, "epic_v2:app", target.clone(), Operation::Install)
            .unwrap();
        assert!(manager.observing());

        let report: Report = serde_json::from_value(json!({
            "host_os": "linux",
            "games": [],
            "libraries": [],
            "volumes": [],
            "warnings": [],
            "owned_account": null
        }))
        .unwrap();
        let running = json!({
            "running": [{
                "id": "OP1",
                "status": "Running",
                "request": { "body": { "actions": [{ "type": "InstallOrUpdate", "sandboxId": "ns", "artifactId": "app", "dir": "/tmp/games/App" }] } },
                "progress": { "bpsOngoingStats": { "state": "Downloading", "updateProgress": 0.4, "downloadSize": 1000, "downloadedBytes": 400 } }
            }],
            "queued": [],
            "suspended": [],
            "completed": []
        });
        manager.apply_operations_snapshot(&report, &running);
        let snap = manager.snapshot();
        let prog = snap.get("epic_v2:app").unwrap();
        assert_eq!(prog.phase, Phase::Downloading);
        assert_eq!(prog.percent, Some(40));
        assert_eq!(prog.downloaded_bytes, Some(400));
        assert!(prog.detail.is_some());

        let job = manager.jobs.read().unwrap().get("epic_v2:app").unwrap().clone();
        manager
            .control_with_api(&api, &report, "epic_v2:app", job, false, None)
            .unwrap();
        assert_eq!(manager.snapshot()["epic_v2:app"].phase, Phase::Paused);

        let job = manager.jobs.read().unwrap().get("epic_v2:app").unwrap().clone();
        manager
            .control_with_api(&api, &report, "epic_v2:app", job, true, None)
            .unwrap();
        assert_eq!(manager.snapshot()["epic_v2:app"].phase, Phase::Starting);

        let auth_failed = json!({
            "running": [],
            "queued": [],
            "suspended": [],
            "completed": [{
                "id": "OP2",
                "status": "Error",
                "errorCode": "Auth",
                "request": { "body": { "actions": [{ "type": "InstallOrUpdate", "sandboxId": "ns", "artifactId": "app", "dir": "" }] } },
                "progress": { "bpsOngoingStats": { "state": "Failed", "updateProgress": -1.0, "downloadSize": 0, "downloadedBytes": 0 } }
            }]
        });
        manager.apply_operations_snapshot(&report, &auth_failed);
        let failed = &manager.snapshot()["epic_v2:app"];
        assert_eq!(failed.phase, Phase::Failed);
        assert_eq!(failed.error, Some(Error::EpicV2SignInRequired));

        server.join().unwrap();
        let requests = seen.lock().unwrap();
        assert!(requests[0].starts_with("POST /api/v1/installation/operations/install "));
        assert!(requests[0].contains("x-epic-machine-secret: test-secret"));
        assert!(requests[1].starts_with("DELETE /api/v1/installation/operations/OP1 "));
        assert!(requests[2].starts_with("POST /api/v1/installation/operations/install "));
    }

    #[test]
    fn proton_runtime_progress_maps_phases_and_clears_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::new(dir.path());
        assert!(!manager.observing());

        let downloading = proton_runtime_progress(&epic_v2::inspector::ProtonInstallProgress {
            version: Some("GE-Proton11-14".into()),
            phase: "downloading".into(),
            downloaded: Some(250_000_000),
            total: Some(500_000_000),
        });
        assert_eq!(downloading.phase, Phase::Downloading);
        assert_eq!(downloading.percent, Some(50));
        assert!(downloading.detail.as_deref().unwrap().contains("GE-Proton11-14"));

        let extracting = proton_runtime_progress(&epic_v2::inspector::ProtonInstallProgress {
            version: Some("GE-Proton11-14".into()),
            phase: "extracting".into(),
            downloaded: None,
            total: None,
        });
        assert_eq!(extracting.phase, Phase::Installing);
        assert_eq!(extracting.percent, Some(100));
        assert_eq!(
            extracting.detail.as_deref(),
            Some("Extracting GE-Proton11-14…")
        );

        {
            *manager.runtime_progress.write().unwrap() = Some(downloading);
            let _guard = RuntimeProgressGuard(&manager.runtime_progress);
            assert!(manager.observing());
            assert!(manager.snapshot().contains_key(epic_v2::RUNTIME_JOB));
        }
        assert!(!manager.observing());
        assert!(!manager.snapshot().contains_key(epic_v2::RUNTIME_JOB));
    }
}
