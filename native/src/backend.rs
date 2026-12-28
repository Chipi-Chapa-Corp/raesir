use crate::{library::CompatibilityBadge, recent::Recent};
use raesir_backend::{
    actions, artwork, client_control, epic_online,
    model::*,
    mount,
    steam_control::{self, Operation, Phase, Progress},
    storage,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

const REMEMBERED_PAGES: usize = 48;
const MEDIA_IMAGE_BYTES: usize = 192 * 1024 * 1024;

/// A decoded details image and its blurred backdrop.
pub type MediaImage = (Arc<gpui::RenderImage>, Option<Arc<gpui::RenderImage>>);

pub struct Backend {
    pub data: PathBuf,
    pub cache: PathBuf,
    mod_manager: raesir_backend::mods::Manager,
    mod_launches: Mutex<Vec<raesir_backend::mods::LaunchTask>>,
    proton: raesir_backend::proton::ProtonManager,
    mangohud: raesir_backend::mangohud::MangoHudStore,
    tuning: raesir_backend::launch_tuning::TuningStore,
    last_diagnostic: Mutex<Option<raesir_backend::diagnostics::DiagnosticReport>>,
    fixture: Option<PathBuf>,
    report: RwLock<Option<Arc<Report>>>,
    raw_report: RwLock<Option<Arc<Report>>>,
    achievement_icons: Mutex<HashMap<String, Arc<gpui::RenderImage>>>,
    // Pages opened this session, so reopening a game renders without skeletons.
    details_pages: Mutex<Recent<Arc<raesir_backend::details::Details>>>,
    stats_pages: Mutex<Recent<Arc<raesir_backend::player_stats::PlayerStats>>>,
    media_images: Mutex<Recent<MediaImage>>,
    operation: Mutex<()>,
    cleanup: Mutex<()>,
    ui: OnceLock<Mutex<serde_json::Map<String, serde_json::Value>>>,
    ui_save: Mutex<()>,
    closing: AtomicBool,
    closed: AtomicBool,
    steam: client_control::Manager,
    steam_jobs: Mutex<HashMap<String, SteamJob>>,
    steam_bridge: Mutex<Option<(String, std::time::SystemTime, bool)>>,
    epic: epic_online::Manager,
    comet: raesir_backend::gog::comet::CometManager,
    downloads: raesir_backend::downloads::Manager,
    client_downloads: raesir_backend::client_downloads::Manager,
    epic_v2_downloads: raesir_backend::epic_v2::downloads::Manager,
    wargaming_updates: raesir_backend::wargaming::UpdateManager,
    replay: raesir_backend::replay::Manager,
    social: raesir_backend::steam::social::SocialManager,
    lan_share: raesir_backend::lan_share::Manager,
    overlay_config: Mutex<raesir_backend::overlay::config::OverlayConfig>,
    maintenance: raesir_backend::moves::MaintenanceManager,
    handoffs: Mutex<HashMap<String, Progress>>,
    handoffs_loaded: OnceLock<()>,
    handoff_scan: Mutex<std::time::Instant>,
    game_checking: AtomicBool,
    mounts: mount::Manager,
    partition_mounts: Mutex<HashMap<String, Result<(), String>>>,
    provider_statuses_cache: Mutex<Option<Vec<raesir_backend::providers::ProviderStatus>>>,
    sessions: Mutex<raesir_backend::game_sessions::SessionStore>,
    live_stats_cache: Mutex<HashMap<String, raesir_backend::details::live_stats::GameLiveStats>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PartitionChoice {
    Mount,
    Ignore,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LibraryFilters {
    pub status: u8,
    pub os: u8,
    pub store: Option<usize>,
    pub access: u8,
    pub verification: Option<CompatibilityBadge>,
}

pub fn rememberable_partition(id: &str) -> bool {
    // Linux discovery falls back to a device path when there is no filesystem UUID.
    !id.is_empty()
        && id != "unknown"
        && !id.starts_with("/dev/")
        && !id.starts_with("windows-device:")
}

#[derive(Clone)]
struct SteamJob {
    root: String,
    library: PathBuf,
    appid: u32,
    progress: Progress,
    started: std::time::Instant,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Details are cached per localized title, like the on-disk details cache.
fn page_key(game: &LibraryGame) -> String {
    format!("{}\n{}\n{:?}", game.key, game.title, game.metadata_steam_appid)
}

fn merge_download_progress(live: Option<Progress>, disk: Progress) -> Progress {
    let mut progress = live.unwrap_or_else(|| disk.clone());
    // Completion also requires Steam's committed manifest and payload.
    if progress.phase == Phase::Complete && disk.phase != Phase::Complete {
        progress.phase = Phase::Installing;
        progress.percent = Some(100);
    }
    if disk.error == Some(steam_control::Error::Disk) {
        return disk;
    }
    progress
}

impl Backend {
    pub fn new() -> Arc<Self> {
        let data = std::env::var_os("RAESIR_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                storage::application_dir(&dirs::data_dir().expect("user data directory"))
            });
        let cache = std::env::var_os("RAESIR_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                storage::application_dir(&dirs::cache_dir().expect("user cache directory"))
            });
        let mod_manager = raesir_backend::mods::Manager::new(&data, &cache);
        let proton = raesir_backend::proton::ProtonManager::new(&data);
        let mangohud = raesir_backend::mangohud::MangoHudStore::new(&data);
        let tuning = raesir_backend::launch_tuning::TuningStore::new(&data);
        let downloads = raesir_backend::downloads::Manager::new(&data);
        let client_downloads = raesir_backend::client_downloads::Manager::new(&data);
        let epic_v2_downloads = raesir_backend::epic_v2::downloads::Manager::new(&data);
        let sessions = raesir_backend::game_sessions::SessionStore::load(&data);
        let replay = raesir_backend::replay::Manager::new(&data);
        let fixture = std::env::var_os("RAESIR_LIBRARY_FIXTURE").map(PathBuf::from);
        let social = raesir_backend::steam::social::SocialManager::new(&data, &cache);
        let lan_share =
            raesir_backend::lan_share::Manager::new_with_autostart(data.clone(), fixture.is_none());
        if fixture.is_none() {
            social.start();
        }
        let overlay_config = Mutex::new(raesir_backend::overlay::config::OverlayConfig::load(&data));
        Arc::new(Self {
            data,
            cache,
            mod_manager,
            mod_launches: Mutex::new(Vec::new()),
            proton,
            mangohud,
            tuning,
            last_diagnostic: Mutex::new(None),
            fixture,
            report: RwLock::new(None),
            raw_report: RwLock::new(None),
            achievement_icons: Mutex::new(HashMap::new()),
            details_pages: Mutex::new(Recent::new(REMEMBERED_PAGES)),
            stats_pages: Mutex::new(Recent::new(REMEMBERED_PAGES)),
            media_images: Mutex::new(Recent::new(MEDIA_IMAGE_BYTES)),
            operation: Mutex::new(()),
            cleanup: Mutex::new(()),
            ui: OnceLock::new(),
            ui_save: Mutex::new(()),
            closing: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            steam: Default::default(),
            steam_jobs: Default::default(),
            steam_bridge: Default::default(),
            epic: Default::default(),
            comet: Default::default(),
            downloads,
            client_downloads,
            epic_v2_downloads,
            wargaming_updates: raesir_backend::wargaming::UpdateManager::new(),
            replay,
            social,
            lan_share,
            overlay_config,
            maintenance: raesir_backend::moves::MaintenanceManager::new(),
            handoffs: Default::default(),
            handoffs_loaded: OnceLock::new(),
            handoff_scan: Mutex::new(std::time::Instant::now()),
            game_checking: AtomicBool::new(false),
            mounts: Default::default(),
            partition_mounts: Default::default(),
            provider_statuses_cache: Mutex::new(None),
            sessions: Mutex::new(sessions),
            live_stats_cache: Mutex::new(HashMap::new()),
        })
    }

    fn ready(&self) -> Result<(), String> {
        if self.closing.load(Ordering::SeqCst) {
            Err("Raesir is closing".into())
        } else {
            Ok(())
        }
    }

    pub(crate) fn nexus_actions_allowed(&self) -> bool {
        self.fixture.is_none()
            && !self.closing.load(Ordering::Relaxed)
            && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none()
            && std::env::var_os("RAESIR_DISABLE_NETWORK").is_none()
    }

    fn set(&self, mut report: Report) -> Arc<Report> {
        report.catalog.retain(raesir_backend::catalog::visible);
        if self.fixture.is_none() {
            let mut steam_names = HashMap::new();
            for game in &report.catalog {
                if game.store == "steam"
                    && let Ok(appid) = game.id.parse::<u32>()
                {
                    steam_names.insert(appid, game.title.clone());
                }
            }
            if !steam_names.is_empty() {
                self.social.update_app_names(steam_names);
            }
            report.warnings.extend(self.mod_manager.recover_staging());
            self.steam_actions(&mut report);
            self.observe_handoffs(&report);
            raesir_backend::ferestre::mark_tested_titles(&mut report);
        }
        for game in &mut report.catalog {
            game.mods = self.mod_manager.summary(game);
            game.modded_launch =
                game.mods.is_none() && self.mod_manager.has_modded_launch(game);
        }
        let mut current = self.report.write().unwrap_or_else(|e| e.into_inner());
        let mut raw = self.raw_report.write().unwrap_or_else(|e| e.into_inner());
        if let Some(previous) = raw.as_ref() {
            for game in &mut report.catalog {
                if game.title == game.id
                    && let Some(old) = previous
                        .catalog
                        .iter()
                        .find(|g| g.key == game.key && g.title != g.id)
                {
                    game.title = old.title.clone();
                }
            }
        }
        *raw = Some(Arc::new(report.clone()));
        drop(raw);
        let settings = raesir_backend::game_settings::load(&self.data);
        raesir_backend::game_settings::apply_to_report(&mut report, &settings);
        let report = Arc::new(report);
        *current = Some(report.clone());
        drop(current);
        self.invalidate_provider_statuses();
        report
    }

    fn set_cached(&self, mut report: Report) -> Arc<Report> {
        report.catalog.retain(raesir_backend::catalog::visible);
        report.volumes.retain(Volume::is_mounted);
        let mut current = self.report.write().unwrap_or_else(|e| e.into_inner());
        *self.raw_report.write().unwrap_or_else(|e| e.into_inner()) =
            Some(Arc::new(report.clone()));
        let settings = raesir_backend::game_settings::load(&self.data);
        raesir_backend::game_settings::apply_to_report(&mut report, &settings);
        let report = Arc::new(report);
        *current = Some(report.clone());
        drop(current);
        self.invalidate_provider_statuses();
        report
    }

    fn reapply_game_settings(&self) -> Option<Arc<Report>> {
        let base = self
            .raw_report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        let mut report = (*base).clone();
        let settings = raesir_backend::game_settings::load(&self.data);
        raesir_backend::game_settings::apply_to_report(&mut report, &settings);
        let report = Arc::new(report);
        *self.report.write().unwrap_or_else(|e| e.into_inner()) = Some(report.clone());
        Some(report)
    }

    pub fn original_game(&self, key: &str) -> Option<LibraryGame> {
        self.raw_report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()?
            .catalog
            .iter()
            .find(|g| g.key == key)
            .cloned()
    }

    fn invalidate_provider_statuses(&self) {
        *self
            .provider_statuses_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub(crate) fn latest_report(&self) -> Option<Arc<Report>> {
        self.report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn cached(&self) -> Result<Option<Arc<Report>>, String> {
        if let Some(path) = &self.fixture {
            let report: Report =
                serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            return Ok(Some(self.set(report)));
        }
        // Return the saved snapshot immediately with zero subprocesses for instant
        // first paint; the background refresh updates live volumes, bridges, and mods.
        Ok(storage::cached(&self.data).map(|report| self.set_cached(report)))
    }

    pub fn scan(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return self.cached()?.ok_or("No fixture library".into());
        }
        let warnings = self.mount_remembered_partitions();
        Ok(self.scan_inventory(warnings))
    }

    fn scan_inventory(&self, warnings: Vec<String>) -> Arc<Report> {
        let provider_paths = self
            .provider_preferences()
            .into_iter()
            .filter_map(|(id, pref)| {
                let path = pref.path?.trim().to_owned();
                (!path.is_empty()).then(|| (id.id().to_owned(), path))
            })
            .collect();
        let options = ScanOptions {
            provider_paths,
            ..ScanOptions::default()
        };
        let mut report = storage::scan_and_save(&self.data, &options);
        report.warnings.extend(warnings);
        self.set(report)
    }

    fn mount_remembered_partitions(&self) -> Vec<String> {
        if Os::host() != Os::Linux || std::env::var_os("RAESIR_DISABLE_MOUNTS").is_some() {
            return Vec::new();
        }
        let choices = self.partition_choices();
        if !choices
            .values()
            .any(|choice| *choice == PartitionChoice::Mount)
        {
            return Vec::new();
        }
        let (volumes, _) = raesir_backend::platform::volumes();
        self.apply_remembered_mounts(&volumes, &choices, |id| self.mounts.mount(id).map(|_| ()))
    }

    fn apply_remembered_mounts(
        &self,
        volumes: &[Volume],
        choices: &HashMap<String, PartitionChoice>,
        mount: impl Fn(&str) -> Result<(), String>,
    ) -> Vec<String> {
        volumes
            .iter()
            .filter(|volume| {
                !volume.is_mounted()
                    && rememberable_partition(&volume.id)
                    && choices.get(&volume.id) == Some(&PartitionChoice::Mount)
                    && !self
                        .partition_mounts
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains_key(&volume.id)
            })
            .filter_map(|volume| {
                let result = mount(&volume.id);
                self.record_partition_mount(&volume.id, &result);
                result
                    .err()
                    .map(|error| format!("Automatic mount failed for {}. {error}", volume.device))
            })
            .collect()
    }

    fn record_partition_mount(&self, id: &str, result: &Result<(), String>) {
        self.partition_mounts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.into(), result.clone());
    }

    pub fn partition_mount_failures(&self) -> HashMap<String, String> {
        self.partition_mounts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|(id, result)| Some((id.clone(), result.as_ref().err()?.clone())))
            .collect()
    }

    pub fn refresh_game_pass(&self, force: bool) -> Result<Option<Arc<Report>>, String> {
        if self.fixture.is_some() {
            return Ok(None);
        }
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        let mut report = self
            .raw_report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|r| (**r).clone())
            .ok_or("Library is not ready")?;
        if !raesir_backend::game_pass::refresh(&self.data, &mut report, force)? {
            return Ok(None);
        }
        self.ready()?;
        storage::write_json(&self.data.join("inventory.json"), &report)?;
        Ok(Some(self.set(report)))
    }

    pub fn ownership(&self) -> Result<Option<Arc<Report>>, String> {
        if self.fixture.is_some() {
            return Ok(None);
        }
        self.ready()?;
        let status = self.steam.status();
        if cfg!(windows) && !status.external_running && status.managed_root.is_none() {
            return Ok(None);
        }
        let root = status
            .managed_root
            .or_else(|| status.clients.first().map(|c| c.root.clone()));
        let Some(root) = root.filter(|_| status.supported) else {
            return Ok(None);
        };
        let owned = self.steam.read_library(&root)?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        storage::write_json(&self.data.join("owned.json"), &owned)?;
        let report = self
            .raw_report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or("Library is still loading")?;
        Ok(Some(self.set(storage::apply_owned(
            &self.data,
            &owned,
            (*report).clone(),
        ))))
    }

    pub fn has_local_steam(&self) -> bool {
        self.fixture.is_none()
            && cfg!(all(target_os = "linux", target_arch = "x86_64"))
            && !client_control::clients().is_empty()
    }

    pub fn steam_shader_settings(
        &self,
    ) -> Result<Option<raesir_backend::steam_shader::ShaderSettings>, String> {
        if !self.has_local_steam() {
            return Ok(None);
        }
        let Some(client) = client_control::clients().into_iter().next() else {
            return Ok(None);
        };
        match self.steam.shader_settings(&client.root, false) {
            Ok(settings) => Ok(Some(settings)),
            Err(
                raesir_backend::steam_shader::Error::NotRunning
                | raesir_backend::steam_shader::Error::NotReady,
            ) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn set_steam_shader_enabled(
        &self,
        enabled: bool,
    ) -> Result<raesir_backend::steam_shader::ShaderSettings, String> {
        let client = client_control::clients()
            .into_iter()
            .next()
            .ok_or("No local Steam client found")?;
        self.steam
            .set_shader_enabled(&client.root, enabled)
            .map_err(String::from)
    }

    pub fn set_steam_shader_background_processing(
        &self,
        enabled: bool,
    ) -> Result<raesir_backend::steam_shader::ShaderSettings, String> {
        let client = client_control::clients()
            .into_iter()
            .next()
            .ok_or("No local Steam client found")?;
        self.steam
            .set_shader_background_processing(&client.root, enabled)
            .map_err(String::from)
    }

    pub fn steam_launch_target(&self, key: &str) -> Option<(PathBuf, u32, PathBuf)> {
        if self.fixture.is_some() || !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return None;
        }
        let report = self.report.read().unwrap_or_else(|e| e.into_inner()).clone()?;
        let game = report.catalog.iter().find(|g| g.key == key)?;
        if game.store != "steam" {
            return None;
        }
        let appid = game.id.parse::<u32>().ok()?;
        let installation = game
            .installations
            .iter()
            .find(|i| i.os == Os::host() && matches!(i.state.as_str(), "installed" | "external"))?;
        let root = raesir_backend::runtime::steam_client_root(Path::new(&installation.library))?;
        Some((root, appid, PathBuf::from(&installation.path)))
    }

    pub fn epic_profiles(&self) -> Vec<String> {
        if self.fixture.is_some() {
            return vec![];
        }
        self.report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|r| r.epic.legendary_available)
            .map(|r| {
                r.epic
                    .sources
                    .iter()
                    .filter(|s| s.local && s.kind == "legendary")
                    .map(|s| s.path.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn refresh_epic(&self, profile: &str) -> Result<Arc<Report>, String> {
        self.ready()?;
        let library = self.epic.refresh(profile)?;
        self.ready()?;
        epic_online::save(&self.data, library)?;
        self.scan()
    }

    pub fn mount(&self, id: &str, remember: bool) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Mounting is disabled in the fixture profile".into());
        }
        if std::env::var_os("RAESIR_DISABLE_MOUNTS").is_some() {
            return Err("Mounting is disabled in this diagnostic profile".into());
        }
        let result = self.mounts.mount(id).map(|_| ());
        self.record_partition_mount(id, &result);
        result?;
        if self.set_partition_choice(id, remember.then_some(PartitionChoice::Mount)) {
            self.save_ui();
        }
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn action(&self, key: &str, kind: &str) -> Result<String, String> {
        self.ready()?;
        if kind == "uninstall"
            && self
                .current_download_progress()
                .get(key)
                .is_some_and(Progress::active)
        {
            return Err("Wait for the game transfer to finish before uninstalling.".into());
        }
        if self.fixture.is_some()
            && !(matches!(kind, "launch" | "launch-modded")
                && raesir_backend::mods::diagnostic_launch_enabled())
        {
            return Err("Client actions are disabled in the fixture profile".into());
        }
        let report = self
            .raw_report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or("Library is still loading")?;
        if matches!(kind, "launch" | "launch-modded") {
            let game = report
                .catalog
                .iter()
                .find(|g| g.key == key)
                .ok_or("Game is no longer in the library")?;
            if self.fixture.is_none()
                && game.store == "wargaming"
                && let Some(notice) = self.wargaming_updates.prelaunch_redirect(&report, game)?
            {
                return Ok(notice);
            }
            let test_args =
                if self.fixture.is_some() && raesir_backend::mods::diagnostic_launch_enabled() {
                    mod_test_args()?
                } else {
                    Vec::new()
                };
            if kind == "launch-modded"
                || self.fixture.is_some() && raesir_backend::mods::diagnostic_launch_enabled()
            {
                let launch = if kind == "launch-modded" {
                    self.mod_manager.launch_modded(&report, game, &test_args)?
                } else {
                    self.mod_manager.launch_vanilla(&report, game, &test_args)?
                };
                self.mod_launches
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(launch);
                return Ok("Sent to modded game".into());
            }
            self.mod_manager.restore_for_game(game)?;
            // Keep plugin lists in step even when the game starts without a loader.
            self.mod_manager.activate_modde(game);
            if game.store == "steam" {
                let mut args = self.mod_manager.vanilla_args(game)?;
                let tuning = self.tuning.get(key);
                args.extend(raesir_backend::launch_tuning::parse_launch_args(
                    &tuning.launch_args,
                ));
                if let Some(script) = tuning.pre_launch_script.as_deref() {
                    raesir_backend::launch_tuning::run_script(script, &tuning.env_vars)?;
                }
                if !args.is_empty() {
                    return actions::launch_with_args(&report, key, &args);
                }
            }
            if cfg!(target_os = "linux") && game.store == "epic_v2" {
                if raesir_backend::eac_setup::needs_prelaunch_check(&game.store, &game.id)
                    && let Ok(report) = raesir_backend::eac_setup::probe()
                    && !report.ready
                {
                    return Err("EAC_SETUP_REQUIRED".into());
                }
                let custom = self.epic_v2_custom_path();
                self.epic_v2_downloads
                    .launch_game(game, custom.as_deref())?;
                return Ok("Sent to Epic v2".into());
            }
            if game.store == "gog" {
                self.prepare_gog_comet(game);
            }
        }
        if kind == "update" {
            self.current_download_progress()
                .remove(key)
                .filter(|p| p.operation == Operation::Update && !matches!(p.phase, Phase::Complete))
                .ok_or("This game has no available update")?;
            self.control_download(key, true)?;
            return Ok("Update requested".into());
        }
        if kind == "steam-downloads" {
            actions::dispatch(&ActionTarget::Url {
                url: "steam://open/downloads".into(),
            })?;
            return Ok("Opened Steam Downloads".into());
        }
        let action = actions::resolve(&report, key, kind)?;
        if kind == "library"
            && let Some(game) = report.catalog.iter().find(|game| game.key == key)
            && self.client_downloads.open_library(&report, game)?
        {
            return Ok(format!("Sent to {}", action.client));
        }
        if kind == "install"
            && let Some(game) = report.catalog.iter().find(|g| g.key == key)
        {
            if game.store == "epic_v2" {
                let custom = self.epic_v2_custom_path();
                self.epic_v2_downloads
                    .start_install(game, Operation::Install, custom.as_deref())?;
                return Ok("Download started".into());
            }
            if game.store == "gog" {
                let custom = self.gog_custom_path();
                if let Some(request) = raesir_backend::downloads::gog_request(
                    &self.data,
                    game,
                    Operation::Install,
                    custom.as_deref(),
                ) {
                    self.downloads.start(request)?;
                    return Ok("Download started".into());
                }
            }
            if let Some(request) = raesir_backend::downloads::install_request(&report, game) {
                self.downloads.start(request)?;
                return Ok("Download started".into());
            }
        }
        if let ActionTarget::Steam {
            root,
            appid,
            operation,
        } = action.target
        {
            let result = self.steam.control(&root, appid, operation.as_str(), true);
            let library = result
                .as_ref()
                .ok()
                .and_then(|status| {
                    steam_control::libraries(Path::new(&root))
                        .into_iter()
                        .find(|(index, _)| *index == status.library)
                        .map(|(_, path)| path)
                })
                .unwrap_or_else(|| Path::new(&root).join("unavailable-library"));
            let mut progress = Progress::starting(operation);
            if let Err(error) = result {
                progress.phase = Phase::Failed;
                progress.error = Some(error);
            }
            self.steam_jobs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(
                    key.into(),
                    SteamJob {
                        root,
                        library,
                        appid,
                        progress,
                        started: std::time::Instant::now(),
                    },
                );
            return result
                .map(|_| "Sent to Steam".into())
                .map_err(|error| error.message().into());
        }
        if kind == "install" {
            return Err("Background installation is unavailable for this game".into());
        }
        if kind == "uninstall"
            && let Some(game) = report.catalog.iter().find(|game| game.key == key)
            && game.store == "gog"
            && matches!(
                &action.target,
                ActionTarget::Command { program, .. } if program == "raesir-gog-uninstall"
            )
        {
            let title = game.title.as_str();
            raesir_backend::gog::uninstall_game(&self.data, &game.id)
                .map_err(|error| format!("Couldn't uninstall {title}: {error}"))?;
            return Ok(format!("Uninstalled {title}"));
        }
        if kind == "uninstall" && matches!(action.target, ActionTarget::Command { .. }) {
            let title = report
                .catalog
                .iter()
                .find(|game| game.key == key)
                .map_or("the game", |game| game.title.as_str());
            actions::run_to_completion(&action.target)
                .map_err(|error| format!("Couldn't uninstall {title}: {error}"))?;
            return Ok(format!("Uninstalled {title}"));
        }
        if kind == "launch" && matches!(action.target, ActionTarget::Command { .. }) {
            let game = report
                .catalog
                .iter()
                .find(|g| g.key == key)
                .ok_or("Game is no longer in the library")?;
            return self.launch_tuned_command(game, &action);
        }
        actions::perform(&report, key, kind)
    }

    fn launch_tuned_command(
        &self,
        game: &LibraryGame,
        action: &GameAction,
    ) -> Result<String, String> {
        let tuning = self.tuning.get(&game.key);
        if let Some(script) = tuning.pre_launch_script.as_deref() {
            raesir_backend::launch_tuning::run_script(script, &tuning.env_vars)?;
        }
        let tools = raesir_backend::launch_tuning::ToolAvailability::probe_with_data(Some(&self.data));
        let defaults = self.tuning.defaults();
        let prepared = raesir_backend::launch_tuning::apply_tuning(
            &action.target,
            game,
            &tuning,
            &defaults,
            &self.data,
            &self.cache,
            &self.proton,
            &self.mangohud,
            &tools,
        )?;
        let mut retried_wineserver = false;
        loop {
            let outcome = actions::launch_monitored(
                &prepared.target,
                &prepared.log_path,
                std::time::Duration::from_secs(raesir_backend::diagnostics::FAST_EXIT_SECS),
                &tuning.companions,
                tuning.post_launch_script.clone(),
            )?;
            let actions::MonitoredLaunch::FastExit {
                exit_code,
                elapsed_ms,
                log,
            } = outcome
            else {
                break;
            };
            let report = raesir_backend::launch_tuning::build_diagnostic_report(
                game,
                &tuning,
                prepared.run_kind,
                prepared.prefix.as_deref(),
                prepared.exe.as_deref(),
                exit_code,
                elapsed_ms,
                log,
                Some(prepared.log_path.clone()),
                &self.cache,
            );
            if cfg!(target_os = "linux")
                && !retried_wineserver
                && report.findings.iter().any(|f| {
                    matches!(
                        f.problem,
                        raesir_backend::diagnostics::DiagnosticProblem::WineserverMismatch
                    )
                })
                && let Some(prefix) = prepared.prefix.as_deref()
                && matches!(
                    raesir_backend::runtime::stop_prefix_wineserver(prefix),
                    Ok(cleanup) if cleanup.cleaned && cleanup.remaining == 0
                )
            {
                retried_wineserver = true;
                continue;
            }
            let failed = exit_code.is_some_and(|code| code != 0) || !report.findings.is_empty();
            if failed {
                *lock(&self.last_diagnostic) = Some(report);
                return Err("LAUNCH_DIAGNOSTIC".into());
            }
            break;
        }
        Ok(action
            .note
            .clone()
            .unwrap_or_else(|| format!("Sent to {}", raesir_backend::catalog::client_label(&action.client))))
    }

    pub fn take_last_diagnostic(&self) -> Option<raesir_backend::diagnostics::DiagnosticReport> {
        lock(&self.last_diagnostic).take()
    }

    pub fn diagnose_quick_exit(
        &self,
        game: &LibraryGame,
        elapsed_ms: u64,
    ) -> Option<raesir_backend::diagnostics::DiagnosticReport> {
        if elapsed_ms >= raesir_backend::diagnostics::FAST_EXIT_SECS * 1000 {
            return None;
        }
        let tuning = self.tuning.get(&game.key);
        let log_path = raesir_backend::launch_tuning::launch_log_path(&self.cache, &game.key);
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        let exe = raesir_backend::launch_tuning::detect_game_executable(game);
        let prefix = self.game_prefix(game, &tuning);
        let run_kind = if Os::host() == Os::Linux && exe.is_some() {
            raesir_backend::diagnostics::RunKind::Proton
        } else {
            raesir_backend::diagnostics::RunKind::Native
        };
        let report = raesir_backend::launch_tuning::build_diagnostic_report(
            game,
            &tuning,
            run_kind,
            prefix.exists().then_some(prefix.as_path()),
            exe.as_deref(),
            None,
            elapsed_ms,
            log,
            log_path.is_file().then_some(log_path),
            &self.cache,
        );
        (!report.findings.is_empty()).then_some(report)
    }

    pub fn apply_diagnostic_fix(
        &self,
        report: &raesir_backend::diagnostics::DiagnosticReport,
        fix: &raesir_backend::diagnostics::DiagnosticFix,
    ) -> Result<String, String> {
        use raesir_backend::diagnostics::DiagnosticFix;
        match fix {
            DiagnosticFix::InstallWinetricks { verbs } => {
                let latest = self.latest_report().ok_or("Library is not ready")?;
                let game = latest
                    .catalog
                    .iter()
                    .find(|g| g.key == report.game_key)
                    .ok_or("Game is no longer in the library")?;
                let tuning = self.tuning.get(&game.key);
                let build = self
                    .proton
                    .resolve_build(tuning.runner.as_deref())
                    .ok_or("No Proton or Wine build available to run winetricks")?;
                let prefix = self.game_prefix(game, &tuning);
                let cmd = raesir_backend::proton::prefixes::build_winetricks_command(
                    &build, &prefix, verbs, true,
                )?;
                actions::run_to_completion(&cmd)?;
                Ok(format!("Installed {}", verbs.join(", ")))
            }
            DiagnosticFix::UseProton => {
                let default_proton = self
                    .proton
                    .installed_builds()
                    .into_iter()
                    .find(|b| b.kind == raesir_backend::proton::RunnerKind::Proton)
                    .ok_or("No Proton build installed. Install one from Settings → Proton.")?;
                self.tuning.update(&report.game_key, |t| {
                    t.runner = Some(default_proton.name.clone());
                })?;
                Ok(format!("Switched runner to {}", default_proton.name))
            }
            DiagnosticFix::RaiseMaxMapCount => {
                raesir_backend::diagnostics::apply_raise_max_map_count()
            }
            DiagnosticFix::DisableEsync => {
                self.tuning.update(&report.game_key, |t| {
                    t.env_vars.insert("PROTON_NO_ESYNC".into(), "1".into());
                    t.env_vars.insert("WINEESYNC".into(), "0".into());
                })?;
                Ok("Disabled esync for this game".into())
            }
            DiagnosticFix::KillWineserver => {
                let latest = self.latest_report().ok_or("Library is not ready")?;
                let game = latest
                    .catalog
                    .iter()
                    .find(|g| g.key == report.game_key)
                    .ok_or("Game is no longer in the library")?;
                let tuning = self.tuning.get(&game.key);
                let prefix = self.game_prefix(game, &tuning);
                let cleanup = raesir_backend::runtime::stop_prefix_wineserver(&prefix)?;
                if cleanup.remaining > 0 {
                    return Err(
                        "Could not stop the running wineserver for this prefix. Close the game or launcher in Steam and try again."
                            .into(),
                    );
                }
                if !cleanup.cleaned {
                    return Err("No running wineserver was found for this prefix.".into());
                }
                Ok("Stopped stale wineserver".into())
            }
            DiagnosticFix::DisableSandbox => {
                self.tuning.update(&report.game_key, |t| {
                    t.sandbox.enabled = false;
                })?;
                Ok("Disabled bubblewrap sandbox for this game".into())
            }
            DiagnosticFix::DisableReShade => {
                self.tuning.update(&report.game_key, |t| {
                    t.reshade.enabled = false;
                })?;
                Ok("Disabled ReShade for this game".into())
            }
        }
    }

    pub fn proton_config(&self) -> raesir_backend::proton::ProtonConfig {
        self.proton.config()
    }

    pub fn set_proton_auto_update_latest(&self, enabled: bool) -> Result<(), String> {
        self.proton.set_auto_update_latest(enabled)
    }

    pub fn set_default_proton(&self, name: Option<String>) -> Result<(), String> {
        self.proton.set_default_proton(name)
    }

    pub fn installed_proton_builds(&self) -> Vec<raesir_backend::proton::InstalledBuild> {
        self.proton.installed_builds()
    }

    pub fn fetch_proton_releases(
        &self,
        source: raesir_backend::proton::ProtonSource,
        force: bool,
    ) -> Result<Vec<raesir_backend::proton::ProtonRelease>, String> {
        self.proton.fetch_releases(source, force)
    }

    pub fn cached_proton_releases(
        &self,
        source: raesir_backend::proton::ProtonSource,
    ) -> Option<Vec<raesir_backend::proton::ProtonRelease>> {
        self.proton.cached_releases(source)
    }

    pub fn active_proton_installs(&self) -> Vec<raesir_backend::proton::ActiveInstall> {
        self.proton.active_installs()
    }

    pub fn install_proton_release(
        &self,
        release: &raesir_backend::proton::ProtonRelease,
    ) -> Result<PathBuf, String> {
        self.proton.install_release(release)
    }

    pub fn cancel_proton_install(&self, version: &str) {
        self.proton.cancel_install(version);
    }

    pub fn remove_proton_build(&self, version: &str) -> Result<(), String> {
        self.proton.remove_build(version)
    }

    pub fn has_proton_update(&self, release: &raesir_backend::proton::ProtonRelease) -> bool {
        self.proton.has_update(release)
    }

    pub fn auto_update_latest_proton(&self) -> Result<Vec<String>, String> {
        if self.fixture.is_some() || std::env::var_os("RAESIR_DISABLE_NETWORK").is_some() {
            return Ok(Vec::new());
        }
        self.proton.auto_update_latest()
    }

    pub fn mangohud_config(&self) -> raesir_backend::mangohud::MangoHudConfig {
        self.mangohud.config()
    }

    pub fn set_mangohud_config(
        &self,
        cfg: raesir_backend::mangohud::MangoHudConfig,
    ) -> Result<(), String> {
        self.mangohud.set_config(cfg)
    }

    pub fn mangohud_state(&self) -> raesir_backend::mangohud::MangoHudInstallState {
        raesir_backend::mangohud::detect_state(&self.data)
    }

    pub fn install_mangohud(&self) -> Result<(), String> {
        self.ready()?;
        raesir_backend::mangohud::install_managed(&self.data).map(|_| ())
    }

    pub fn uninstall_mangohud(&self) -> Result<(), String> {
        self.ready()?;
        raesir_backend::mangohud::uninstall_managed(&self.data)
    }

    pub fn game_tuning(&self, key: &str) -> raesir_backend::launch_tuning::GameTuning {
        self.tuning.get(key)
    }

    pub fn set_game_tuning(
        &self,
        key: &str,
        tuning: raesir_backend::launch_tuning::GameTuning,
    ) -> Result<(), String> {
        self.tuning.set(key, tuning)
    }

    pub fn launch_defaults(&self) -> raesir_backend::launch_tuning::GlobalLaunchDefaults {
        self.tuning.defaults()
    }

    pub fn update_launch_defaults(
        &self,
        mutate: impl FnOnce(&mut raesir_backend::launch_tuning::GlobalLaunchDefaults),
    ) -> Result<raesir_backend::launch_tuning::GlobalLaunchDefaults, String> {
        self.tuning.update_defaults(mutate)
    }

    pub fn gamemode_state(&self) -> raesir_backend::launch_tuning::gamemode::GameModeInstallState {
        raesir_backend::launch_tuning::gamemode::detect_state(&self.data)
    }

    pub fn install_gamemode(&self) -> Result<(), String> {
        self.ready()?;
        raesir_backend::launch_tuning::gamemode::install_managed(&self.data)
    }

    pub fn uninstall_gamemode(&self) -> Result<(), String> {
        self.ready()?;
        raesir_backend::launch_tuning::gamemode::uninstall_managed(&self.data)
    }

    pub fn detected_gpus(&self) -> Vec<raesir_backend::launch_tuning::gpu::DetectedGpu> {
        raesir_backend::launch_tuning::gpu::detect_gpus()
    }

    pub fn resolved_umu_id(
        &self,
        game: &LibraryGame,
        user_override: Option<&str>,
    ) -> Option<raesir_backend::launch_tuning::umu::ResolvedUmu> {
        let db = raesir_backend::launch_tuning::umu::load_cached(&self.cache);
        raesir_backend::launch_tuning::umu::resolve(
            &db,
            &game.store,
            &game.id,
            &game.title,
            user_override,
        )
    }

    pub fn inspect_reshade(
        &self,
        game: &LibraryGame,
        cfg: &raesir_backend::launch_tuning::reshade::ReShadeConfig,
    ) -> raesir_backend::launch_tuning::reshade::ReShadeInspection {
        let exe = raesir_backend::launch_tuning::detect_game_executable(game);
        let dir = raesir_backend::launch_tuning::local_install_dir(game);
        let db = raesir_backend::diagnostics::anticheat::load_cached(&self.cache);
        raesir_backend::launch_tuning::reshade::inspect_game(
            exe.as_deref(),
            dir.as_deref(),
            &game.store,
            &game.id,
            &game.title,
            &db,
            cfg,
        )
    }

    pub fn refresh_compatibility_databases(&self) {
        if self.fixture.is_some() || std::env::var_os("RAESIR_DISABLE_NETWORK").is_some() {
            return;
        }
        let _ = raesir_backend::launch_tuning::umu::refresh_cache_if_needed(&self.cache);
        let _ = raesir_backend::diagnostics::anticheat::refresh_cache_if_needed(&self.cache);
    }

    pub fn game_prefix(
        &self,
        game: &LibraryGame,
        tuning: &raesir_backend::launch_tuning::GameTuning,
    ) -> PathBuf {
        if let Some(custom) = tuning
            .wine_prefix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return PathBuf::from(custom);
        }
        if let Some(action) = &game.launch
            && let Some(existing) = raesir_backend::launch_tuning::command_prefix(&action.target)
        {
            return existing;
        }
        raesir_backend::proton::prefixes::default_prefix_for_game(&self.data, &game.key)
    }

    pub fn run_winecfg(&self, game: &LibraryGame) -> Result<(), String> {
        let tuning = self.tuning.get(&game.key);
        let build = self
            .proton
            .resolve_build(tuning.runner.as_deref())
            .ok_or("No Proton or Wine build available")?;
        let prefix = self.game_prefix(game, &tuning);
        let _ = raesir_backend::runtime::ensure_compatible_wineserver(
            &prefix,
            raesir_backend::proton::prefixes::wineserver_for_build(&build).as_deref(),
        );
        let umu_id = self
            .resolved_umu_id(game, tuning.umu_game_id.as_deref())
            .map(|r| r.id);
        let cmd = raesir_backend::proton::prefixes::build_winecfg_command(
            &build,
            &prefix,
            umu_id.as_deref(),
        );
        actions::dispatch(&cmd)
    }

    pub fn run_winetricks(&self, game: &LibraryGame, verbs: &[String]) -> Result<(), String> {
        let tuning = self.tuning.get(&game.key);
        let build = self
            .proton
            .resolve_build(tuning.runner.as_deref())
            .ok_or("No Proton or Wine build available")?;
        let prefix = self.game_prefix(game, &tuning);
        let _ = raesir_backend::runtime::ensure_compatible_wineserver(
            &prefix,
            raesir_backend::proton::prefixes::wineserver_for_build(&build).as_deref(),
        );
        let cmd = raesir_backend::proton::prefixes::build_winetricks_command(
            &build, &prefix, verbs, false,
        )?;
        actions::dispatch(&cmd)
    }

    pub fn run_prefix_exe(&self, game: &LibraryGame, exe: &Path) -> Result<(), String> {
        let tuning = self.tuning.get(&game.key);
        let build = self
            .proton
            .resolve_build(tuning.runner.as_deref())
            .ok_or("No Proton or Wine build available")?;
        let prefix = self.game_prefix(game, &tuning);
        let _ = raesir_backend::runtime::ensure_compatible_wineserver(
            &prefix,
            raesir_backend::proton::prefixes::wineserver_for_build(&build).as_deref(),
        );
        let umu_id = self
            .resolved_umu_id(game, tuning.umu_game_id.as_deref())
            .map(|r| r.id);
        let cmd = raesir_backend::proton::prefixes::build_prefix_exe_command(
            &build,
            &prefix,
            exe,
            &[],
            umu_id.as_deref(),
        );
        actions::dispatch(&cmd)
    }

    pub(crate) fn quit_game(
        &self,
        key: &str,
        processes: &[raesir_backend::game_sessions::ProcessId],
    ) -> Result<(), String> {
        self.ready()?;
        if self.fixture.is_some() && !raesir_backend::mods::diagnostic_launch_enabled() {
            return Err("Game actions are disabled in this fixture profile".into());
        }
        let report = self.latest_report().ok_or("Library is still loading")?;
        let game = report
            .catalog
            .iter()
            .find(|game| game.key == key)
            .ok_or("Game is no longer in the library")?;
        raesir_backend::game_sessions::quit(game, processes)
    }

    fn save_handoffs(&self) {
        let handoffs = self.handoffs.lock().unwrap_or_else(|e| e.into_inner());
        let active: HashMap<_, _> = handoffs
            .iter()
            .filter(|(_, progress)| progress.phase != Phase::Failed)
            .collect();
        let _ = storage::write_json(&self.data.join("client-downloads.json"), &active);
    }

    fn observe_handoffs(&self, report: &Report) {
        self.handoffs_loaded.get_or_init(|| {
            if let Ok(bytes) = std::fs::read(self.data.join("client-downloads.json"))
                && let Ok(mut saved) = serde_json::from_slice::<HashMap<String, Progress>>(&bytes)
            {
                saved.retain(|_, progress| progress.phase != Phase::Failed);
                *self.handoffs.lock().unwrap_or_else(|e| e.into_inner()) = saved;
            }
        });
        {
            let mut handoffs = self.handoffs.lock().unwrap_or_else(|e| e.into_inner());
            for (key, progress) in handoffs.iter_mut().filter(|(_, p)| p.active()) {
                if let Some(game) = report.catalog.iter().find(|g| &g.key == key) {
                    if raesir_backend::catalog::local(&game.installations) {
                        progress.phase = Phase::Complete;
                        progress.percent = Some(100);
                        progress.detail = None;
                    } else if game
                        .installations
                        .iter()
                        .any(|i| i.os == Os::host() && i.state == "incomplete")
                    {
                        progress.phase = Phase::Installing;
                        progress.detail = Some(format!(
                            "Installation managed by {}",
                            raesir_backend::catalog::client_label(&game.client)
                        ));
                    } else {
                        // An old request may have stopped at an unopened client dialog.
                        progress.phase = Phase::Failed;
                        progress.detail = Some("The client did not start this installation".into());
                    }
                } else {
                    progress.phase = Phase::Failed;
                    progress.detail = Some("Game is no longer in this library".into());
                }
            }
        }
        self.save_handoffs();
    }

    fn steam_actions(&self, report: &mut Report) {
        let client = client_control::clients().into_iter().next();
        let bridge = client.as_ref().is_some_and(|client| {
            let Some(library) = steam_control::client_library_path(Path::new(&client.root)) else {
                return false;
            };
            let Ok(modified) = std::fs::metadata(library).and_then(|m| m.modified()) else {
                return false;
            };
            let mut cached = self.steam_bridge.lock().unwrap_or_else(|p| p.into_inner());
            if let Some((root, stamp, available)) = cached.as_ref()
                && root == &client.root
                && *stamp == modified
            {
                return *available;
            }
            if !self.steam.running() {
                // The helper verifies the private interface again before a user
                // request can act. Discovery can leave a closed client closed.
                return true;
            }
            let result = self.steam.control(&client.root, 0, "probe", false);
            if result.is_ok() || matches!(result, Err(steam_control::Error::Unavailable)) {
                *cached = Some((client.root.clone(), modified, result.is_ok()));
            }
            !matches!(result, Err(steam_control::Error::Unavailable))
        });
        let mut jobs = self.steam_jobs.lock().unwrap_or_else(|p| p.into_inner());
        for game in report.catalog.iter_mut().filter(|g| g.store == "steam") {
            let Some(client) = &client else {
                game.install = None;
                game.uninstall = None;
                continue;
            };
            let Ok(appid) = game.id.parse::<u32>() else {
                game.install = None;
                continue;
            };
            let local = raesir_backend::catalog::local(&game.installations);
            if bridge {
                let operation = if local {
                    Operation::Uninstall
                } else {
                    Operation::Install
                };
                let action = GameAction {
                    client: "Steam".into(),
                    target: ActionTarget::Steam {
                        root: client.root.clone(),
                        appid,
                        operation,
                    },
                    note: (operation == Operation::Install)
                        .then(|| "Install in Steam's main local library.".into()),
                };
                if local {
                    game.uninstall = Some(action);
                } else if game.in_library && game.client_os.contains(&Os::host()) {
                    game.install = Some(action);
                } else {
                    game.install = None;
                }
            } else {
                game.install = None;
                game.uninstall = None;
            }
            // Adopt downloads already in progress, including after restarting
            // Raesir. A missing payload by itself is not a download operation.
            if jobs.get(&game.key).is_some_and(|job| {
                job.progress.phase == Phase::Failed
                    && job.progress.operation == Operation::Uninstall
                    && !local
            }) {
                jobs.remove(&game.key);
            }
            if !jobs.contains_key(&game.key)
                || jobs.get(&game.key).is_some_and(|job| {
                    job.progress.phase == Phase::Available
                        || (job.progress.phase == Phase::Failed
                            && job.progress.operation == Operation::Install)
                        || (!job.progress.controllable
                            && job.progress.operation == Operation::Update)
                })
            {
                let operation = if steam_control::installed_payload(Path::new(&client.root), appid)
                {
                    Operation::Update
                } else {
                    Operation::Install
                };
                let progress = steam_control::progress(Path::new(&client.root), appid, operation);
                if matches!(
                    progress.phase,
                    Phase::Available
                        | Phase::Queued
                        | Phase::Downloading
                        | Phase::Installing
                        | Phase::Paused
                ) {
                    let mut progress = progress;
                    progress.controllable = bridge;
                    jobs.insert(
                        game.key.clone(),
                        SteamJob {
                            root: client.root.clone(),
                            library: steam_control::app_library(Path::new(&client.root), appid)
                                .unwrap_or_else(|| PathBuf::from(&client.root)),
                            appid,
                            progress,
                            started: std::time::Instant::now(),
                        },
                    );
                } else if progress.phase == Phase::Complete {
                    jobs.remove(&game.key);
                }
            }
        }
    }

    pub fn watch_client_downloads(&self) -> bool {
        self.fixture.is_none()
            && (self.client_downloads.observing()
                || self.epic_v2_downloads.observing()
                || self.wargaming_updates.observing()
                || self.maintenance.has_active())
    }

    pub fn download_progress(&self) -> HashMap<String, Progress> {
        if self.fixture.is_none() {
            self.downloads.advance_queue();
            self.wargaming_updates.refresh();
            if let Some(report) = self
                .report
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                self.client_downloads.refresh(&report, false);
                let custom = self.epic_v2_custom_path();
                self.epic_v2_downloads.refresh(&report, custom.as_deref());
                if self.automatic_game_updates() {
                    self.client_downloads.automatic(&report);
                }
            }
        }
        let observing = self
            .handoffs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(Progress::active)
            || self
                .client_downloads
                .snapshot()
                .values()
                .any(Progress::active)
            || self.epic_v2_downloads.observing();
        let due = {
            let mut last = self.handoff_scan.lock().unwrap_or_else(|e| e.into_inner());
            let due = observing && last.elapsed().as_secs() >= 5;
            if due {
                *last = std::time::Instant::now();
            }
            due
        };
        if due {
            let _ = self.scan();
        }
        // Never hold the job lock across client IPC: the UI reads this cache.
        let pending: Vec<_> = self
            .steam_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, job)| job.progress.active() || job.progress.phase == Phase::Available)
            .map(|(key, job)| (key.clone(), job.clone()))
            .collect();
        for (key, snapshot) in pending {
            let library = if snapshot.progress.phase == Phase::Starting {
                steam_control::app_library(Path::new(&snapshot.root), snapshot.appid)
                    .unwrap_or_else(|| snapshot.library.clone())
            } else {
                snapshot.library.clone()
            };
            let disk = steam_control::progress_in_library(
                &library,
                snapshot.appid,
                snapshot.progress.operation,
            );
            let live = if snapshot.progress.operation.downloads()
                && snapshot.progress.controllable
                && snapshot.progress.phase != Phase::Available
            {
                self.steam
                    .control(&snapshot.root, snapshot.appid, "status", false)
                    .ok()
                    .map(|status| status.progress(snapshot.progress.operation))
            } else {
                None
            };
            let mut progress = merge_download_progress(live, disk);
            progress.controllable = snapshot.progress.controllable;
            if progress.phase == Phase::Available && snapshot.progress.phase == Phase::Starting {
                progress.phase = Phase::Starting;
            }
            if progress.phase == Phase::Starting
                && snapshot.progress.controllable
                && snapshot.started.elapsed().as_secs() > 60
            {
                progress.phase = Phase::Failed;
                progress.error = Some(steam_control::Error::Rejected);
            }
            let mut jobs = self.steam_jobs.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(job) = jobs.get_mut(&key)
                && job.started == snapshot.started
            {
                progress.error = progress.error.or(job.progress.error);
                job.progress = progress;
                job.library = library;
            }
        }
        self.current_download_progress()
    }

    pub fn control_download(&self, key: &str, resume: bool) -> Result<(), String> {
        self.control_download_with_steam_start(key, resume, true)
    }

    fn control_download_with_steam_start(
        &self,
        key: &str,
        resume: bool,
        allow_start: bool,
    ) -> Result<(), String> {
        use steam_control::Error;
        if self.ready().is_err() || self.fixture.is_some() {
            return Err(Error::Unavailable.message().into());
        }
        if let Some(report) = self
            .report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            if resume
                && let Some(reason) = report
                    .catalog
                    .iter()
                    .find(|game| game.key == key)
                    .and_then(actions::install_limitation)
            {
                return Err(reason.into());
            }
            if self.client_downloads.control(&report, key, resume)? {
                return Ok(());
            }
            let custom = self.epic_v2_custom_path();
            if self
                .epic_v2_downloads
                .control(&report, key, resume, custom.as_deref())?
            {
                return Ok(());
            }
            if key.starts_with("wargaming:") {
                if !resume {
                    return Err("Pause updates directly in Wargaming Game Center.".into());
                }
                if !allow_start {
                    return Ok(());
                }
                if self.wargaming_updates.start_update(&report, key)? {
                    return Ok(());
                }
                return Err("This game has no available update".into());
            }
        }
        if self.downloads.request(key).is_some() {
            return self.downloads.control(key, resume);
        }
        let snapshot = self
            .steam_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .filter(|job| {
                job.progress.operation.downloads() && job.progress.phase != Phase::Complete
            })
            .cloned()
            .ok_or_else(|| Error::Busy.message().to_string())?;
        if !snapshot.progress.controllable {
            return Err(Error::Unavailable.message().into());
        }
        let result = self.steam.control(
            &snapshot.root,
            snapshot.appid,
            if resume { "resume" } else { "pause" },
            allow_start,
        );
        if let Some(job) = self
            .steam_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(key)
        {
            job.started = std::time::Instant::now();
            match result {
                Ok(_) => {
                    job.progress.phase = if resume {
                        Phase::Starting
                    } else {
                        Phase::Paused
                    };
                    job.progress.error = None;
                    job.progress.scheduled_at = None;
                }
                Err(error) => job.progress.error = Some(error),
            }
        }
        result.map(|_| ()).map_err(|e| e.message().to_string())
    }

    pub fn current_download_progress(&self) -> HashMap<String, Progress> {
        let mut progress: HashMap<_, _> = self
            .steam_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(key, job)| (key.clone(), job.progress.clone()))
            .collect();
        progress.extend(self.downloads.snapshot());
        progress.extend(
            self.handoffs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        );
        progress.extend(self.client_downloads.snapshot());
        progress.extend(self.epic_v2_downloads.snapshot());
        progress.extend(self.wargaming_updates.snapshot());
        progress.extend(self.maintenance.snapshot());
        if self.fixture.is_some()
            && let Ok(bytes) = std::fs::read(self.data.join("download-progress.json"))
            && let Ok(fixture) = serde_json::from_slice::<HashMap<String, Progress>>(&bytes)
        {
            progress.extend(fixture);
        }
        progress
    }

    pub fn finish_download_jobs(&self) {
        self.downloads.finish();
        self.client_downloads.finish();
        self.epic_v2_downloads.finish();
        self.wargaming_updates.finish();
        self.maintenance.finish();
        self.handoffs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, p| p.phase != Phase::Complete);
        if self.fixture.is_none() {
            self.save_handoffs();
        }
        self.steam_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|_, job| job.progress.phase != Phase::Complete);
    }

    pub fn dismiss_download_failures(&self, seen: &HashMap<String, Progress>) {
        self.downloads.dismiss_failed(seen);
        self.client_downloads.dismiss_failed(seen);
        self.epic_v2_downloads.dismiss_failed(seen);
        self.maintenance.dismiss_failed(seen);
        self.handoffs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key, progress| {
                progress.phase != Phase::Failed || seen.get(key) != Some(progress)
            });
        self.steam_jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key, job| {
                job.progress.phase != Phase::Failed || seen.get(key) != Some(&job.progress)
            });
    }

    pub fn automatic_game_updates(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("automatic_game_updates")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    pub fn set_automatic_game_updates(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("automatic_game_updates".into(), serde_json::json!(enabled));
    }

    pub fn exit_with_game(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("exit_with_game")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_exit_with_game(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("exit_with_game".into(), serde_json::json!(enabled));
    }

    pub fn always_show_drive_filter(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("always_show_drive_filter")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_always_show_drive_filter(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("always_show_drive_filter".into(), serde_json::json!(enabled));
    }

    pub fn always_show_linux_compatibility(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("always_show_linux_compatibility")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_always_show_linux_compatibility(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                "always_show_linux_compatibility".into(),
                serde_json::json!(enabled),
            );
    }

    pub fn close_to_tray(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("close_to_tray")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_close_to_tray(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("close_to_tray".into(), serde_json::json!(enabled));
    }

    pub fn start_with_system(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("start_with_system")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_start_with_system(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("start_with_system".into(), serde_json::json!(enabled));
    }

    pub fn is_default_data_dir(&self) -> bool {
        self.fixture.is_none() && std::env::var_os("RAESIR_DATA_DIR").is_none()
    }

    pub fn sync_autostart(&self) -> Result<(), String> {
        raesir_backend::autostart::sync(self.start_with_system(), self.is_default_data_dir())
    }

    pub fn dismissed_app_update(&self) -> Option<String> {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("dismissed_app_update")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }

    pub fn set_dismissed_app_update(&self, version: Option<&str>) {
        let mut ui = self.ui().lock().unwrap_or_else(|e| e.into_inner());
        match version {
            Some(version) => {
                ui.insert("dismissed_app_update".into(), serde_json::json!(version));
            }
            None => {
                ui.remove("dismissed_app_update");
            }
        }
    }

    pub fn app_update_etag(&self) -> Option<String> {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("app_update_etag")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }

    pub fn set_app_update_etag(&self, etag: Option<&str>) {
        let mut ui = self.ui().lock().unwrap_or_else(|e| e.into_inner());
        match etag {
            Some(etag) => {
                ui.insert("app_update_etag".into(), serde_json::json!(etag));
            }
            None => {
                ui.remove("app_update_etag");
            }
        }
    }

    pub fn recent_launched_games(&self) -> Vec<String> {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("recent_games")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn record_launched_game(&self, key: &str) {
        let mut recent = self.recent_launched_games();
        recent.retain(|existing| existing != key);
        recent.insert(0, key.to_owned());
        recent.truncate(10);
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("recent_games".into(), serde_json::json!(recent));
    }

    pub fn tray_recent_games(&self) -> Vec<(String, String)> {
        let Some(report) = self.latest_report() else {
            return Vec::new();
        };
        let mut local_games: Vec<&LibraryGame> = report
            .catalog
            .iter()
            .filter(|game| {
                game.launch.is_some() && raesir_backend::catalog::local(&game.installations)
            })
            .collect();
        let mut out = Vec::new();
        for key in self.recent_launched_games() {
            if let Some(pos) = local_games.iter().position(|g| g.key == key) {
                let game = local_games.remove(pos);
                out.push((game.key.clone(), game.title.clone()));
                if out.len() >= crate::tray::MAX_RECENT_TRAY_GAMES {
                    return out;
                }
            }
        }
        local_games.sort_by(|a, b| {
            let a_last = a
                .steam_play_history
                .and_then(|h| h.last_played)
                .unwrap_or(0);
            let b_last = b
                .steam_play_history
                .and_then(|h| h.last_played)
                .unwrap_or(0);
            b_last
                .cmp(&a_last)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        for game in local_games {
            out.push((game.key.clone(), game.title.clone()));
            if out.len() >= crate::tray::MAX_RECENT_TRAY_GAMES {
                break;
            }
        }
        out
    }

    pub fn create_shortcut(&self, key: &str) -> Result<String, String> {
        self.ready()?;
        if self.fixture.is_some() || std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
            return Err("Shortcut creation is disabled in this profile".into());
        }
        let report = self.latest_report().ok_or("Library is still loading")?;
        let game = report
            .catalog
            .iter()
            .find(|g| g.key == key)
            .ok_or("Game is no longer in the library")?;
        let icon_png = self.shortcut_icon_png(game);
        raesir_backend::shortcuts::create_game_shortcut(
            &self.data,
            &game.key,
            &game.title,
            icon_png.as_deref(),
        )?;
        Ok(format!("Created shortcut for {}", game.title))
    }

    fn shortcut_icon_png(&self, game: &LibraryGame) -> Option<Vec<u8>> {
        let source_path = game
            .cover
            .as_ref()
            .filter(|p| Path::new(p).is_file())
            .cloned()
            .or_else(|| {
                artwork::cached(game, &self.cache.join("artwork")).map(|art| art.path)
            })?;
        let img = image_codec::ImageReader::open(source_path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        let square = img.resize_to_fill(256, 256, image_codec::imageops::FilterType::Lanczos3);
        let mut png = std::io::Cursor::new(Vec::new());
        square
            .write_to(&mut png, image_codec::ImageFormat::Png)
            .ok()?;
        Some(png.into_inner())
    }

    pub fn app_install_kind(&self) -> raesir_backend::updater::InstallKind {
        raesir_backend::updater::detect_install_kind()
    }

    pub fn check_app_update(&self) -> Result<Option<raesir_backend::updater::Release>, String> {
        if self.fixture.is_some() || self.closing.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let kind = self.app_install_kind();
        if !kind.self_update_allowed() {
            return Ok(None);
        }
        let current = raesir_backend::updater::Version::current();
        let etag = self.app_update_etag();
        match raesir_backend::updater::check_for_update(&kind, &current, etag.as_deref())? {
            raesir_backend::updater::UpdateCheck::Available { release, etag } => {
                if let Some(etag) = etag {
                    self.set_app_update_etag(Some(&etag));
                    self.save_ui();
                }
                if self.dismissed_app_update().as_deref() == Some(release.version.as_str()) {
                    Ok(None)
                } else {
                    Ok(Some(release))
                }
            }
            _ => Ok(None),
        }
    }

    pub fn apply_app_update(
        &self,
        release: &raesir_backend::updater::Release,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(raesir_backend::updater::DownloadProgress),
    ) -> Result<raesir_backend::updater::PreparedUpdate, raesir_backend::updater::UpdateError> {
        let kind = self.app_install_kind();
        raesir_backend::updater::stage_and_apply_update(
            release,
            &kind,
            &self.cache,
            cancel,
            on_progress,
        )
    }

    pub fn console_on_connect(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("console_on_connect")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_console_on_connect(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("console_on_connect".into(), serde_json::json!(enabled));
    }

    pub fn console_sounds(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("console_sounds")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_console_sounds(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("console_sounds".into(), serde_json::json!(enabled));
    }

    pub fn console_haptics(&self) -> bool {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("console_haptics")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_console_haptics(&self, enabled: bool) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("console_haptics".into(), serde_json::json!(enabled));
    }

    pub fn check_game_updates(&self, force: bool) -> (HashMap<String, Progress>, Vec<String>) {
        if self.fixture.is_some()
            || self.closing.load(Ordering::SeqCst)
            || std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some()
        {
            return (self.current_download_progress(), vec![]);
        }
        if self.game_checking.swap(true, Ordering::SeqCst) {
            return (self.current_download_progress(), vec![]);
        }
        struct CheckGuard<'a>(&'a AtomicBool);
        impl Drop for CheckGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _guard = CheckGuard(&self.game_checking);
        let report = self
            .report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(report) = report else {
            return (HashMap::new(), vec![]);
        };
        self.steam_actions(&mut (*report).clone());
        let mut errors = self.downloads.check_updates(&report, force);
        errors.extend(self.client_downloads.refresh(&report, true));
        errors.extend(self.wargaming_updates.check_updates(&report, force));
        if self.automatic_game_updates() {
            let steam_running = self.steam.running();
            for (key, progress) in self.current_download_progress() {
                if progress.operation == Operation::Update
                    && progress.phase == Phase::Available
                    && progress.controllable
                    && !key.starts_with("wargaming:")
                    && (!key.starts_with("steam:")
                        || (steam_running && progress.scheduled_at.is_none()))
                    && let Err(error) = self.control_download_with_steam_start(&key, true, false)
                {
                    errors.push(error);
                }
            }
        }
        (self.download_progress(), errors)
    }

    pub fn mod_catalog(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<raesir_backend::mods::Snapshot, String> {
        self.ready()?;
        self.mod_manager.snapshot(game, refresh)
    }

    pub fn nexus_catalog(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<Option<raesir_backend::mods::Snapshot>, String> {
        self.ready()?;
        self.mod_manager.nexus_snapshot(game, refresh)
    }

    pub fn nexus_page(
        &self,
        domain: &str,
        query: &str,
        offset: u32,
        order: raesir_backend::mods::CatalogOrder,
        refresh: bool,
    ) -> Result<raesir_backend::mods::CatalogPage, String> {
        self.ready()?;
        self.mod_manager
            .nexus_page(domain, query, offset, order, refresh)
    }

    pub fn gamebanana_game(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<Option<u64>, String> {
        self.ready()?;
        self.mod_manager.gamebanana_game(game, refresh)
    }

    pub fn gamebanana_page(
        &self,
        game: u64,
        query: &str,
        page: u32,
        order: raesir_backend::mods::CatalogOrder,
        refresh: bool,
    ) -> Result<raesir_backend::mods::CatalogPage, String> {
        self.ready()?;
        self.mod_manager
            .gamebanana_page(game, query, page, order, refresh)
    }

    pub fn modworkshop_game(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<Option<u64>, String> {
        self.ready()?;
        self.mod_manager.modworkshop_game(game, refresh)
    }

    pub fn modworkshop_page(
        &self,
        game: u64,
        query: &str,
        page: u32,
        order: raesir_backend::mods::CatalogOrder,
        refresh: bool,
    ) -> Result<raesir_backend::mods::CatalogPage, String> {
        self.ready()?;
        self.mod_manager
            .modworkshop_page(game, query, page, order, refresh)
    }

    pub fn hexium_game(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<Option<String>, String> {
        self.ready()?;
        self.mod_manager.hexium_game(game, refresh)
    }

    pub fn hexium_page(
        &self,
        slug: &str,
        query: &str,
        page: u32,
        order: raesir_backend::mods::CatalogOrder,
        refresh: bool,
    ) -> Result<raesir_backend::mods::CatalogPage, String> {
        self.ready()?;
        self.mod_manager
            .hexium_page(slug, query, page, order, refresh)
    }

    pub fn workshop_page(
        &self,
        game: &LibraryGame,
        query: &str,
        page: u32,
        order: raesir_backend::mods::CatalogOrder,
        refresh: bool,
    ) -> Result<raesir_backend::mods::CatalogPage, String> {
        self.ready()?;
        self.mod_manager
            .workshop_page(game, query, page, order, refresh)
    }

    pub fn mod_auto_updates_enabled(&self) -> bool {
        let test = cfg!(debug_assertions)
            && std::env::var_os("RAESIR_MODS_TEST_UPDATES").is_some_and(|v| v == "1");
        (self.fixture.is_none() || test)
            && (std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() || test)
    }

    pub fn auto_update_mods(
        &self,
        startup: bool,
    ) -> Result<Option<(raesir_backend::mods::UpdateReport, Option<Arc<Report>>)>, String> {
        self.ready()?;
        if !self.mod_auto_updates_enabled() {
            return Ok(None);
        }
        let Some(report) = self
            .report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return Ok(None);
        };
        let result = self
            .mod_manager
            .auto_update(&report.catalog, startup, &self.closing)?;
        if self.closing.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let report = if result.updated.is_empty() {
            None
        } else {
            Some(self.refresh_mods()?)
        };
        Ok(Some((result, report)))
    }

    pub fn mod_launch_progress(&self) -> (bool, Vec<String>) {
        let mut jobs = self.mod_launches.lock().unwrap_or_else(|e| e.into_inner());
        let mut errors = Vec::new();
        jobs.retain(|job| match job.poll() {
            None => true,
            Some(result) => {
                if let Err(error) = result {
                    errors.push(error);
                }
                false
            }
        });
        (!jobs.is_empty(), errors)
    }

    pub fn install_mod(
        &self,
        game: &LibraryGame,
        package: &str,
    ) -> Result<(raesir_backend::mods::Snapshot, Arc<Report>), String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod installation is disabled in this fixture profile".into());
        }
        let snapshot = self.mod_manager.install(game, package)?;
        Ok((snapshot, self.refresh_mods()?))
    }

    pub fn choose_mod_profile(
        &self,
        game: &LibraryGame,
        profile: &str,
    ) -> Result<Arc<Report>, String> {
        self.ready()?;
        self.mod_manager.select(game, profile)?;
        self.refresh_mods()
    }

    pub fn mod_details(
        &self,
        game: &LibraryGame,
        package: &str,
        nexus_domain: Option<&str>,
    ) -> Result<raesir_backend::details::Details, String> {
        self.ready()?;
        match nexus_domain {
            Some(domain) => self.mod_manager.nexus_details(domain, package),
            None => self.mod_manager.details(game, package),
        }
    }

    pub fn uninstall_mod(
        &self,
        game: &LibraryGame,
        package: &str,
    ) -> Result<(raesir_backend::mods::Snapshot, Arc<Report>), String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod changes are disabled in this fixture profile".into());
        }
        let snapshot = if package.starts_with("nexus:") {
            self.mod_manager.uninstall_nexus(game, package)?
        } else {
            self.mod_manager.uninstall(game, package)?
        };
        Ok((snapshot, self.refresh_mods()?))
    }

    pub fn import_deadlock_mod(
        &self,
        game: &LibraryGame,
        archive: &Path,
    ) -> Result<(raesir_backend::mods::Snapshot, Arc<Report>), String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod changes are disabled in this fixture profile".into());
        }
        let snapshot = self.mod_manager.import_deadlock_mod(game, archive)?;
        Ok((snapshot, self.refresh_mods()?))
    }

    pub fn import_nexus_mod(
        &self,
        game: &LibraryGame,
        url: &str,
        archive: &Path,
        folder: &str,
    ) -> Result<(raesir_backend::mods::Snapshot, Arc<Report>), String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod changes are disabled in this fixture profile".into());
        }
        let snapshot = self.mod_manager.import_nexus(game, url, archive, folder)?;
        Ok((snapshot, self.refresh_mods()?))
    }

    pub fn install_nexus_mod(
        &self,
        game: &LibraryGame,
        id: &str,
        name: Option<&str>,
        file: Option<u64>,
    ) -> Result<(raesir_backend::mods::NexusInstall, Option<Arc<Report>>), String> {
        if !self.nexus_actions_allowed() {
            return Err("Nexus Mods installation is disabled in this session".into());
        }
        let result = self
            .mod_manager
            .install_from_nexus(game, id, name, file, || !self.nexus_actions_allowed())?;
        let report = if matches!(result, raesir_backend::mods::NexusInstall::Installed(_)) {
            Some(self.refresh_mods()?)
        } else {
            None
        };
        Ok((result, report))
    }

    pub fn install_nxm_mod(
        &self,
        game: &LibraryGame,
        link: &raesir_backend::mods::NxmLink,
    ) -> Result<(raesir_backend::mods::NexusInstall, Option<Arc<Report>>), String> {
        if !self.nexus_actions_allowed() {
            return Err("Nexus Mods installation is disabled in this session".into());
        }
        let result = self
            .mod_manager
            .install_from_nxm(game, link, || !self.nexus_actions_allowed())?;
        let report = if matches!(result, raesir_backend::mods::NexusInstall::Installed(_)) {
            Some(self.refresh_mods()?)
        } else {
            None
        };
        Ok((result, report))
    }

    pub fn overwrite_summary(&self, game: &LibraryGame) -> raesir_backend::mods::OverwriteSummary {
        self.mod_manager.overwrite_summary(game)
    }

    pub fn overwrite_dir(&self, game: &LibraryGame) -> Option<PathBuf> {
        self.mod_manager.overwrite_dir(game)
    }

    pub fn clear_overwrite(&self, game: &LibraryGame) -> Result<(), String> {
        self.ready()?;
        self.mod_manager.clear_overwrite(game)
    }

    pub fn promote_overwrite_to_mod(
        &self,
        game: &LibraryGame,
        name: &str,
    ) -> Result<(raesir_backend::mods::Profile, Arc<Report>), String> {
        self.ready()?;
        let profile = self.mod_manager.promote_overwrite_to_mod(game, name)?;
        let report = self.refresh_mods()?;
        Ok((profile, report))
    }

    pub fn mod_conflicts(&self, game: &LibraryGame) -> raesir_backend::mods::ConflictReport {
        self.mod_manager.mod_conflicts(game)
    }

    pub fn reorder_mod(
        &self,
        game: &LibraryGame,
        id: &str,
        target_index: usize,
    ) -> Result<Option<raesir_backend::mods::Profile>, String> {
        self.ready()?;
        self.mod_manager.reorder_mod(game, id, target_index)
    }

    pub fn move_mod(
        &self,
        game: &LibraryGame,
        id: &str,
        delta: isize,
    ) -> Result<Option<raesir_backend::mods::Profile>, String> {
        self.ready()?;
        self.mod_manager.move_mod(game, id, delta)
    }

    pub fn set_mod_enabled(
        &self,
        game: &LibraryGame,
        id: &str,
        enabled: bool,
    ) -> Result<(Option<raesir_backend::mods::Profile>, Arc<Report>), String> {
        self.ready()?;
        let profile = self.mod_manager.set_mod_enabled(game, id, enabled)?;
        let report = self.refresh_mods()?;
        Ok((profile, report))
    }

    pub fn detected_script_extender(
        &self,
        game: &LibraryGame,
    ) -> Option<(raesir_backend::mods::DetectedExtender, bool)> {
        self.mod_manager.detected_script_extender(game)
    }

    pub fn set_use_script_extender(&self, game: &LibraryGame, enabled: bool) -> Result<(), String> {
        self.ready()?;
        self.mod_manager.set_use_script_extender(game, enabled)
    }

    pub fn bethesda_plugins(&self, game: &LibraryGame) -> Vec<raesir_backend::mods::PluginEntry> {
        self.mod_manager.bethesda_plugins(game)
    }

    pub fn set_bethesda_plugin_enabled(
        &self,
        game: &LibraryGame,
        plugin: &str,
        enabled: bool,
    ) -> Result<Vec<raesir_backend::mods::PluginEntry>, String> {
        self.ready()?;
        self.mod_manager
            .set_bethesda_plugin_enabled(game, plugin, enabled)
    }

    pub fn move_bethesda_plugin(
        &self,
        game: &LibraryGame,
        plugin: &str,
        delta: isize,
    ) -> Result<Vec<raesir_backend::mods::PluginEntry>, String> {
        self.ready()?;
        self.mod_manager.move_bethesda_plugin(game, plugin, delta)
    }

    pub fn mod_uri_handlers_enabled(&self) -> bool {
        lock(self.ui())
            .get("mod_uri_handlers")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    pub fn set_mod_uri_handlers_enabled(&self, enabled: bool) {
        lock(self.ui()).insert("mod_uri_handlers".into(), serde_json::json!(enabled));
    }

    pub fn uri_handlers_registered(&self) -> bool {
        raesir_backend::mods::uri_handler::handler_status()
            == raesir_backend::mods::HandlerStatus::Registered
    }

    pub fn ensure_uri_handlers_on_startup(&self) -> bool {
        if !self.mod_uri_handlers_enabled() {
            return self.uri_handlers_registered();
        }
        if self.uri_handlers_registered() {
            return true;
        }
        if self.fixture.is_some() || !cfg!(target_os = "linux") {
            return false;
        }
        self.set_uri_handlers_registered(true).unwrap_or(false)
    }

    pub fn set_uri_handlers_registered(&self, enabled: bool) -> Result<bool, String> {
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Could not locate Raesir executable: {e}"))?;
            raesir_backend::mods::uri_handler::register_handlers(&exe)?;
            self.set_mod_uri_handlers_enabled(true);
            self.save_ui();
            Ok(true)
        } else {
            raesir_backend::mods::uri_handler::unregister_handlers()?;
            self.set_mod_uri_handlers_enabled(false);
            self.save_ui();
            Ok(false)
        }
    }

    pub fn drain_pending_uris(&self) -> Vec<String> {
        raesir_backend::mods::uri_handler::drain_uris(&self.cache)
    }

    pub fn mod_files(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<Vec<raesir_backend::mods::ModFile>, String> {
        self.ready()?;
        self.mod_manager.mod_files(game, id)
    }

    pub fn modde_profile(
        &self,
        game: &LibraryGame,
    ) -> Result<Option<raesir_backend::mods::Profile>, String> {
        self.ready()?;
        self.mod_manager.modde_profile(game)
    }

    pub fn install_modde_mod(
        &self,
        game: &LibraryGame,
        package: &str,
    ) -> Result<raesir_backend::mods::Profile, String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod installation is disabled in this fixture profile".into());
        }
        self.mod_manager.install_modde(game, package)
    }

    pub fn uninstall_modde_mod(
        &self,
        game: &LibraryGame,
        package: &str,
    ) -> Result<raesir_backend::mods::Profile, String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod changes are disabled in this fixture profile".into());
        }
        self.mod_manager.uninstall_modde(game, package)
    }

    /// Choices offered by a FOMOD or BAIN archive waiting to install.
    pub fn install_options(
        &self,
        game: &LibraryGame,
        session: &str,
    ) -> Result<raesir_backend::mods::fomod::Wizard, String> {
        self.ready()?;
        self.mod_manager.install_options(game, session)
    }

    pub fn install_with_options(
        &self,
        game: &LibraryGame,
        session: &str,
        choices: &raesir_backend::mods::fomod::Choices,
    ) -> Result<raesir_backend::mods::Profile, String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod installation is disabled in this fixture profile".into());
        }
        self.mod_manager.install_with_options(game, session, choices)
    }

    pub fn discard_install_options(&self, session: &str) {
        self.mod_manager.discard_install_options(session);
    }

    pub fn import_local_modde(
        &self,
        game: &LibraryGame,
        archive: &Path,
    ) -> Result<raesir_backend::mods::Profile, String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod changes are disabled in this fixture profile".into());
        }
        self.mod_manager.import_local_modde(game, archive)
    }

    pub fn workshop_installed(&self, game: &LibraryGame) -> Vec<u64> {
        self.mod_manager.workshop_installed(game)
    }

    pub fn workshop_change(
        &self,
        game: &LibraryGame,
        package: &str,
        subscribe: bool,
    ) -> Result<Vec<u64>, String> {
        self.ready()?;
        if self.fixture.is_some() && std::env::var_os("RAESIR_MODS_TEST_INSTALL").is_none() {
            return Err("Mod changes are disabled in this fixture profile".into());
        }
        self.mod_manager.workshop_change(game, package, subscribe)
    }

    pub fn edit_mod_profile(
        &self,
        game: &LibraryGame,
        operation: &str,
        id: &str,
        name: &str,
    ) -> Result<(raesir_backend::mods::Snapshot, Arc<Report>), String> {
        self.ready()?;
        match operation {
            "create" => self.mod_manager.create_profile(game, name)?,
            "rename" => self.mod_manager.rename_profile(game, id, name)?,
            "delete" => self.mod_manager.delete_profile(game, id)?,
            _ => return Err("Unknown profile action".into()),
        }
        Ok((
            self.mod_manager.snapshot(game, false)?,
            self.refresh_mods()?,
        ))
    }

    pub fn refresh_mods(&self) -> Result<Arc<Report>, String> {
        self.ready()?;
        let report = self
            .raw_report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or("Library is not ready")?;
        Ok(self.set((*report).clone()))
    }

    pub fn hero_assets(&self, game: &LibraryGame) -> artwork::HeroAssets {
        if self.fixture.is_some()
            && std::env::var_os("RAESIR_ARTWORK_NETWORK_FIXTURE").is_none()
        {
            return artwork::HeroAssets::default();
        }
        artwork::hero_assets(game, &self.cache.join("artwork"))
    }

    pub fn artwork_cancelable(
        &self,
        game: &LibraryGame,
        cancel: &AtomicBool,
    ) -> Result<artwork::Artwork, String> {
        self.ready()?;
        let result = if self.fixture.is_some()
            && std::env::var_os("RAESIR_ARTWORK_NETWORK_FIXTURE").is_none()
        {
            game.cover
                .as_ref()
                .filter(|p| Path::new(p).is_file())
                .map(|path| artwork::Artwork {
                    path: path.clone(),
                    title: None,
                })
                .ok_or("No fixture cover".into())
        } else {
            artwork::fetch_cancelable(game, &self.cache.join("artwork"), cancel)
        };
        result.or_else(|error| {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(error);
            }
            let Some(media) = self
                .cached_details(game)
                .and_then(|details| details.first_screenshot().cloned())
            else {
                return Err(error);
            };
            self.detail_media(&media.url)
                .map(|path| artwork::Artwork { path, title: None })
                .map_err(|_| error)
        })
    }

    pub fn support(&self, project: &str) -> Result<(), String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Project links are disabled in the fixture profile".into());
        }
        actions::support(project)
    }

    pub fn configure_ferestre(
        &self,
        setup: crate::library::FerestreSetup,
    ) -> Result<(Option<Arc<Report>>, Result<bool, String>), String> {
        use crate::library::FerestreSetup;
        use raesir_backend::ferestre::{self, CliOperation};
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Ferestre setup is disabled in the fixture profile".into());
        }
        let manage = |operation| ferestre::manage_cli(&self.downloads, operation);
        let result = match setup {
            FerestreSetup::Install => manage(CliOperation::Install),
            FerestreSetup::UpdateCli => manage(CliOperation::Update),
            FerestreSetup::MaintainCli => manage(CliOperation::Repair),
            FerestreSetup::UninstallCli => manage(CliOperation::Uninstall),
            FerestreSetup::SignIn => ferestre::sign_in(),
            FerestreSetup::SignOut => ferestre::sign_out(),
            FerestreSetup::Runtime => ferestre::start_runtime(&self.downloads, false).map(|()| true),
            FerestreSetup::MaintainRuntime => {
                ferestre::start_runtime(&self.downloads, true).map(|()| true)
            }
        };
        let refresh = match setup {
            FerestreSetup::SignIn | FerestreSetup::UpdateCli => matches!(result, Ok(true)),
            _ => true,
        };
        self.invalidate_provider_statuses();
        Ok((refresh.then(|| self.scan()).transpose()?, result))
    }

    pub fn refresh_ferestre(&self) -> Result<(), String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Ok(());
        }
        raesir_backend::ferestre::refresh_library()
    }

    pub fn cached_details(&self, game: &LibraryGame) -> Option<raesir_backend::details::Details> {
        let mut details = raesir_backend::details::cached(game, &self.cache.join("details"))?;
        self.attach_local_captures(&game.key, &mut details);
        Some(details)
    }

    pub fn attach_local_captures(
        &self,
        game_key: &str,
        details: &mut raesir_backend::details::Details,
    ) {
        let captures = raesir_backend::replay::library::media_for_game(&self.data, game_key);
        if captures.is_empty() {
            return;
        }
        let mut merged = Vec::with_capacity(captures.len() + details.media.len());
        for item in captures {
            if !details.media.iter().any(|existing| existing.url == item.url) {
                merged.push(item);
            }
        }
        merged.append(&mut details.media);
        details.media = merged;
    }

    pub fn invalidate_details_memory(&self, game: &LibraryGame) {
        if let Some(cached) = self.remembered_details(game) {
            let mut updated = (*cached).clone();
            self.attach_local_captures(&game.key, &mut updated);
            self.remember_details(game, updated);
        }
    }

    pub fn remembered_details(
        &self,
        game: &LibraryGame,
    ) -> Option<Arc<raesir_backend::details::Details>> {
        lock(&self.details_pages).get(&page_key(game))
    }

    pub fn remember_details(
        &self,
        game: &LibraryGame,
        details: raesir_backend::details::Details,
    ) -> Arc<raesir_backend::details::Details> {
        let details = Arc::new(details);
        lock(&self.details_pages).insert(page_key(game), details.clone(), 1);
        details
    }

    pub fn remembered_mod_details(
        &self,
        key: &str,
    ) -> Option<Arc<raesir_backend::details::Details>> {
        lock(&self.details_pages).get(&format!("mod\n{key}"))
    }

    pub fn remember_mod_details(
        &self,
        key: &str,
        details: raesir_backend::details::Details,
    ) -> Arc<raesir_backend::details::Details> {
        let details = Arc::new(details);
        lock(&self.details_pages).insert(format!("mod\n{key}"), details.clone(), 1);
        details
    }

    pub fn invalidate_details(&self, game_key: &str) {
        lock(&self.details_pages).remove_prefix(&format!("{game_key}\n"));
    }

    pub fn game_override(&self, key: &str) -> raesir_backend::game_settings::GameOverride {
        raesir_backend::game_settings::get(&self.data, key)
    }

    pub fn update_game_override(
        &self,
        key: &str,
        mutate: impl FnOnce(&mut raesir_backend::game_settings::GameOverride),
    ) -> Result<(raesir_backend::game_settings::GameOverride, Option<Arc<Report>>), String> {
        let updated = raesir_backend::game_settings::update(&self.data, key, mutate)?;
        self.invalidate_details(key);
        Ok((updated, self.reapply_game_settings()))
    }

    pub fn import_local_cover(
        &self,
        key: &str,
        source: &Path,
    ) -> Result<(raesir_backend::game_settings::GameOverride, Option<Arc<Report>>), String> {
        raesir_backend::game_settings::import_local_cover(&self.data, key, source)?;
        let updated = raesir_backend::game_settings::get(&self.data, key);
        Ok((updated, self.reapply_game_settings()))
    }

    pub fn import_remote_cover(
        &self,
        key: &str,
        url: &str,
    ) -> Result<(raesir_backend::game_settings::GameOverride, Option<Arc<Report>>), String> {
        raesir_backend::game_settings::import_remote_cover(&self.data, key, url)?;
        let updated = raesir_backend::game_settings::get(&self.data, key);
        Ok((updated, self.reapply_game_settings()))
    }

    pub fn reset_game_cover(
        &self,
        key: &str,
    ) -> Result<(raesir_backend::game_settings::GameOverride, Option<Arc<Report>>), String> {
        let updated = raesir_backend::game_settings::reset_cover(&self.data, key)?;
        Ok((updated, self.reapply_game_settings()))
    }

    pub fn search_covers(
        &self,
        source: raesir_backend::game_settings::CoverSource,
        query: &str,
        launchbox_path: Option<&str>,
    ) -> Result<Vec<raesir_backend::game_settings::CoverCandidate>, String> {
        self.ready()?;
        match source {
            raesir_backend::game_settings::CoverSource::LaunchBox => {
                raesir_backend::game_settings::search_launchbox_covers(query, launchbox_path)
            }
        }
    }

    pub fn search_steam_matches(
        &self,
        query: &str,
    ) -> Result<Vec<raesir_backend::game_settings::SteamMatch>, String> {
        self.ready()?;
        raesir_backend::game_settings::search_steam_matches(query)
    }

    pub fn search_launchbox_games(
        &self,
        query: &str,
    ) -> Result<Vec<raesir_backend::game_settings::LaunchBoxMatch>, String> {
        self.ready()?;
        raesir_backend::game_settings::search_launchbox_games(query)
    }

    pub fn cached_hltb(
        &self,
        game: &LibraryGame,
    ) -> Option<Option<raesir_backend::hltb::HltbEntry>> {
        let entry = self.game_override(&game.key);
        raesir_backend::hltb::cached(&self.cache, &game.key, &game.title, entry.hltb.as_ref())
    }

    pub fn fetch_hltb(
        &self,
        game: &LibraryGame,
        year: Option<i32>,
        force: bool,
    ) -> Result<Option<raesir_backend::hltb::HltbEntry>, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Ok(self.cached_hltb(game).flatten());
        }
        let entry = self.game_override(&game.key);
        raesir_backend::hltb::get_or_fetch(
            &self.cache,
            &game.key,
            &game.title,
            year,
            entry.hltb.as_ref(),
            force,
        )
    }

    pub fn search_hltb(&self, query: &str) -> Result<Vec<raesir_backend::hltb::SearchHit>, String> {
        self.ready()?;
        raesir_backend::hltb::search(query)
    }

    pub fn set_hltb_match(
        &self,
        game: &LibraryGame,
        hit: Option<&raesir_backend::hltb::SearchHit>,
    ) -> Result<(Option<raesir_backend::hltb::HltbEntry>, raesir_backend::game_settings::GameOverride), String> {
        let (override_val, entry) = match hit {
            Some(hit) if hit.game_id != 0 => {
                let saved =
                    raesir_backend::hltb::save_manual_hit(&self.cache, &game.key, &game.title, hit)?;
                (
                    raesir_backend::hltb::HltbOverride::Game { id: hit.game_id },
                    Some(saved),
                )
            }
            _ => {
                raesir_backend::hltb::forget_cache(&self.cache, &game.key);
                (raesir_backend::hltb::HltbOverride::None, None)
            }
        };
        let updated = raesir_backend::game_settings::update(&self.data, &game.key, |o| {
            o.hltb = Some(override_val);
        })?;
        Ok((entry, updated))
    }

    pub fn clear_hltb_match(
        &self,
        game_key: &str,
    ) -> Result<raesir_backend::game_settings::GameOverride, String> {
        raesir_backend::hltb::forget_cache(&self.cache, game_key);
        raesir_backend::game_settings::update(&self.data, game_key, |o| {
            o.hltb = None;
        })
    }

    pub fn remembered_stats(
        &self,
        game: &LibraryGame,
    ) -> Option<Arc<raesir_backend::player_stats::PlayerStats>> {
        lock(&self.stats_pages).get(&page_key(game))
    }

    pub fn remember_stats(
        &self,
        game: &LibraryGame,
        stats: raesir_backend::player_stats::PlayerStats,
    ) -> Arc<raesir_backend::player_stats::PlayerStats> {
        let stats = Arc::new(stats);
        lock(&self.stats_pages).insert(page_key(game), stats.clone(), 1);
        stats
    }

    pub fn remembered_media(&self, url: &str) -> Option<MediaImage> {
        lock(&self.media_images).get(url)
    }

    pub fn remember_media(&self, url: String, image: MediaImage) {
        let bytes = [Some(&image.0), image.1.as_ref()]
            .into_iter()
            .flatten()
            .map(|image| image.as_bytes(0).map_or(0, <[u8]>::len))
            .sum();
        lock(&self.media_images).insert(url, image, bytes);
    }

    pub fn refresh_cached_review_authors(
        &self,
        game: &LibraryGame,
    ) -> Option<raesir_backend::details::Details> {
        if self.fixture.is_some() {
            return None;
        }
        raesir_backend::details::refresh_cached_review_authors(game, &self.cache.join("details"))
    }

    pub fn player_stats(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> raesir_backend::player_stats::PlayerStats {
        let mut stats = if self.fixture.is_some() {
            std::fs::read(self.data.join("player-stats.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .and_then(|v| serde_json::from_value(v.get(&game.key)?.clone()).ok())
                .unwrap_or_default()
        } else {
            let report = self
                .report
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            match report {
                Some(report) if refresh => raesir_backend::player_stats::refresh_with_data(
                    game,
                    &report,
                    &self.cache.join("player-stats"),
                    Some(&self.data),
                ),
                Some(report) => raesir_backend::player_stats::cached_with_data(
                    game,
                    &report,
                    &self.cache.join("player-stats"),
                    Some(&self.data),
                ),
                None => Default::default(),
            }
        };
        let now = raesir_backend::util::unix_now();
        let (local_seconds, local_last_played) = {
            let store = lock(&self.sessions);
            let secs = store.local_playtime_seconds(&game.key, now);
            let last = store
                .all_sessions_including_active(now)
                .into_iter()
                .filter(|s| s.game_key == game.key)
                .map(|s| s.ended_at.max(s.started_at))
                .max();
            (secs, last)
        };
        if local_seconds > 0 {
            stats.playtime_seconds = Some(stats.playtime_seconds.unwrap_or(0).max(local_seconds));
        }
        if let Some(last) = local_last_played {
            stats.last_played = Some(stats.last_played.unwrap_or(0).max(last));
        }
        stats
    }

    pub fn start_play_session(&self, game_key: &str, title: &str) {
        let now = raesir_backend::util::unix_now();
        let _ = lock(&self.sessions).start(game_key, title, now);
    }

    pub fn checkpoint_play_session(&self, game_key: &str) {
        let now = raesir_backend::util::unix_now();
        let _ = lock(&self.sessions).checkpoint(game_key, now);
    }

    pub fn finish_play_session(&self, game_key: &str) {
        let now = raesir_backend::util::unix_now();
        let _ = lock(&self.sessions).finish(game_key, now);
    }

    pub fn local_playtime_seconds(&self, game_key: &str) -> u64 {
        let now = raesir_backend::util::unix_now();
        lock(&self.sessions).local_playtime_seconds(game_key, now)
    }

    pub fn game_session_history(
        &self,
        game_key: &str,
        recent_limit: usize,
    ) -> raesir_backend::game_sessions::GameSessionHistory {
        let now = raesir_backend::util::unix_now();
        let today = raesir_backend::game_sessions::date_from_unix(now);
        let sessions = lock(&self.sessions).all_sessions_including_active(now);
        raesir_backend::game_sessions::game_history(&sessions, game_key, today, recent_limit)
    }

    fn all_time_sessions(&self, now: u64) -> Vec<raesir_backend::game_sessions::PlaySession> {
        let mut sessions = lock(&self.sessions).all_sessions_including_active(now);
        let report = self.latest_report();
        let Some(report) = report else {
            return sessions;
        };
        let mut local_by_game: HashMap<String, u64> = HashMap::new();
        for s in &sessions {
            *local_by_game.entry(s.game_key.clone()).or_default() += s.duration_seconds;
        }
        let snapshots = raesir_backend::player_stats::library_playtime_snapshots(
            &report,
            &self.cache.join("player-stats"),
        );
        for snap in snapshots {
            let local = local_by_game.get(&snap.game_key).copied().unwrap_or(0);
            let extra = snap.playtime_seconds.saturating_sub(local);
            if extra == 0 {
                continue;
            }
            let anchor = snap.last_played.unwrap_or(0);
            sessions.push(raesir_backend::game_sessions::PlaySession {
                id: format!("store:{}", snap.game_key),
                game_key: snap.game_key,
                title: snap.title,
                started_at: anchor,
                ended_at: anchor,
                duration_seconds: extra,
                imported: true,
            });
        }
        sessions
    }

    fn beaten_set(&self, year: i32) -> std::collections::HashSet<String> {
        lock(&self.sessions)
            .goals()
            .get(&year)
            .map(|g| g.beaten_games.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn tracked_sessions(&self, now: u64) -> Vec<raesir_backend::game_sessions::PlaySession> {
        let mut sessions = lock(&self.sessions).all_sessions_including_active(now);
        if let Some(report) = self.latest_report() {
            let mut local_recent_by_game: HashMap<String, u64> = HashMap::new();
            let window_start = now.saturating_sub(30 * 86_400);
            for s in &sessions {
                if s.started_at >= window_start {
                    *local_recent_by_game.entry(s.game_key.clone()).or_default() +=
                        s.duration_seconds;
                }
            }
            for mut sc in raesir_backend::player_stats::recent_shortcut_sessions(&report, now) {
                let local = local_recent_by_game
                    .get(&sc.game_key)
                    .copied()
                    .unwrap_or(0);
                let extra = sc.duration_seconds.saturating_sub(local);
                if extra > 0 {
                    sc.duration_seconds = extra;
                    sessions.push(sc);
                }
            }
        }
        sessions
    }

    pub fn period_stats(
        &self,
        period: raesir_backend::game_sessions::StatsPeriod,
        anchor: raesir_backend::game_sessions::NaiveDate,
        titles: &HashMap<String, String>,
    ) -> raesir_backend::game_sessions::PeriodStats {
        let now = raesir_backend::util::unix_now();
        let today = raesir_backend::game_sessions::date_from_unix(now);
        if period == raesir_backend::game_sessions::StatsPeriod::AllTime {
            let sessions = self.all_time_sessions(now);
            let store = lock(&self.sessions);
            return raesir_backend::game_sessions::aggregate_period(
                &sessions,
                period,
                anchor,
                today,
                store.goals(),
                titles,
            );
        }
        let local = self.tracked_sessions(now);
        let mut stats = {
            let store = lock(&self.sessions);
            raesir_backend::game_sessions::aggregate_period(
                &local,
                period,
                anchor,
                today,
                store.goals(),
                titles,
            )
        };
        let year = raesir_backend::game_sessions::date_year(anchor);
        if let Some(replay) = self.any_cached_steam_replay(year) {
            let beaten = self.beaten_set(year);
            replay.merge_into_period_stats(&mut stats, period, anchor, &local, &beaten);
        }
        stats
    }

    pub fn year_in_review(
        &self,
        year: i32,
        titles: &HashMap<String, String>,
    ) -> raesir_backend::game_sessions::YearInReview {
        let now = raesir_backend::util::unix_now();
        let today = raesir_backend::game_sessions::date_from_unix(now);
        let local = self.tracked_sessions(now);
        let mut review = {
            let store = lock(&self.sessions);
            raesir_backend::game_sessions::year_in_review(
                &local,
                year,
                today,
                store.goals(),
                titles,
            )
        };
        if let Some(replay) = self.any_cached_steam_replay(year) {
            let beaten = self.beaten_set(year);
            replay.merge_into_year_in_review(&mut review, &local, &beaten);
        }
        let (ach_total, ach_rare) = raesir_backend::player_stats::yearly_achievements_summary(
            &self.cache.join("player-stats"),
            year,
        );
        review.achievements_unlocked = review.achievements_unlocked.max(ach_total);
        review.rare_achievements = review.rare_achievements.max(ach_rare);
        if let Some(report) = self.latest_report() {
            let details_root = self.cache.join("details");
            let mut per_game_secs: HashMap<String, u64> = HashMap::new();
            for session in &local {
                let d = raesir_backend::game_sessions::date_from_unix(session.started_at);
                if raesir_backend::game_sessions::date_year(d) == year {
                    *per_game_secs.entry(session.game_key.clone()).or_default() +=
                        session.duration_seconds;
                }
            }
            for top in &review.top_games {
                let slot = per_game_secs.entry(top.game_key.clone()).or_default();
                *slot = (*slot).max(top.total_seconds);
            }
            let mut genre_secs: HashMap<String, u64> = HashMap::new();
            for (game_key, secs) in per_game_secs {
                if secs == 0 {
                    continue;
                }
                let Some(game) = report.catalog.iter().find(|g| g.key == game_key) else {
                    continue;
                };
                if let Some(details) = raesir_backend::details::cached(game, &details_root) {
                    for genre in details.genres {
                        let name = genre.trim();
                        if !name.is_empty() {
                            *genre_secs.entry(name.to_owned()).or_default() += secs;
                        }
                    }
                }
            }
            let mut genres: Vec<(String, u64)> = genre_secs.into_iter().collect();
            genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            genres.truncate(6);
            review.top_genres = genres;
        }
        review
    }

    pub fn available_stat_years(&self) -> Vec<i32> {
        let now = raesir_backend::util::unix_now();
        let today = raesir_backend::game_sessions::date_from_unix(now);
        let local = lock(&self.sessions).all_sessions_including_active(now);
        let mut years: std::collections::BTreeSet<i32> =
            raesir_backend::game_sessions::available_years(&local, today)
                .into_iter()
                .collect();
        if let Some(steam_id) = self.steam_replay_account() {
            for y in raesir_backend::steam::replay::cached_years(&self.cache, &steam_id) {
                years.insert(y);
            }
        }
        years.into_iter().rev().collect()
    }

    pub fn any_cached_steam_replay(
        &self,
        year: i32,
    ) -> Option<raesir_backend::steam::replay::SteamReplay> {
        let steam_id = self.steam_replay_account()?;
        raesir_backend::steam::replay::load_any_cached(&self.cache, &steam_id, year)
    }

    pub fn set_yearly_goal_target(&self, year: i32, target: Option<u32>) {
        let _ = lock(&self.sessions).set_yearly_goal_target(year, target);
    }

    pub fn toggle_beaten_game(&self, year: i32, game_key: &str) -> bool {
        lock(&self.sessions)
            .toggle_beaten_game(year, game_key)
            .unwrap_or(false)
    }

    pub fn is_beaten(&self, year: i32, game_key: &str) -> bool {
        lock(&self.sessions).is_beaten(year, game_key)
    }

    pub fn steam_replay_account(&self) -> Option<String> {
        let report = self.report.read().unwrap_or_else(|e| e.into_inner()).clone()?;
        raesir_backend::steam::replay::detected_steam_id(&report)
    }

    pub fn cached_steam_replay(&self, year: i32) -> Option<raesir_backend::steam::replay::SteamReplay> {
        let steam_id = self.steam_replay_account()?;
        let now = raesir_backend::util::unix_now();
        let current_year = raesir_backend::game_sessions::date_year(
            raesir_backend::game_sessions::date_from_unix(now),
        );
        raesir_backend::steam::replay::load_cached(&self.cache, &steam_id, year, now, current_year)
    }

    pub fn fetch_steam_replay(
        &self,
        year: i32,
        known_titles: &HashMap<u32, String>,
        force_refresh: bool,
    ) -> Result<raesir_backend::steam::replay::SteamReplay, raesir_backend::steam::replay::SteamReplayError>
    {
        let Some(steam_id) = self.steam_replay_account() else {
            return Err(raesir_backend::steam::replay::SteamReplayError::NoAccount);
        };
        if self.fixture.is_some() {
            return Err(raesir_backend::steam::replay::SteamReplayError::NotAvailable {
                steam_id,
                year,
            });
        }
        raesir_backend::steam::replay::fetch(
            &steam_id,
            year,
            &self.cache,
            known_titles,
            force_refresh,
        )
    }

    pub fn steam_replay_cover(&self, url: &str) -> Result<Arc<gpui::RenderImage>, String> {
        if url.is_empty() {
            return Err("No cover URL".into());
        }
        let path = self.detail_media(url)?;
        let mut pixels = image_codec::ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?
            .thumbnail(400, 600)
            .into_rgba8();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Ok(Arc::new(gpui::RenderImage::new(vec![
            image_codec::Frame::new(pixels),
        ])))
    }

    pub fn details(&self, game: &LibraryGame) -> Result<raesir_backend::details::Details, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return self
                .cached_details(game)
                .ok_or("No details in this diagnostic profile".into());
        }
        let mut details = raesir_backend::details::fetch(game, &self.cache.join("details"))?;
        self.attach_local_captures(&game.key, &mut details);
        Ok(details)
    }

    pub fn details_core(
        &self,
        game: &LibraryGame,
    ) -> Result<(raesir_backend::details::Details, Option<String>), String> {
        self.ready()?;
        if self.fixture.is_some() {
            return self
                .cached_details(game)
                .map(|details| (details, None))
                .ok_or("No details in this diagnostic profile".into());
        }
        let (mut details, parent) =
            raesir_backend::details::fetch_core(game, &self.cache.join("details"))?;
        self.attach_local_captures(&game.key, &mut details);
        Ok((details, parent))
    }

    pub fn details_enrich(
        &self,
        game: &LibraryGame,
        details: raesir_backend::details::Details,
        parent: Option<String>,
    ) -> Result<raesir_backend::details::Details, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Ok(details);
        }
        let report = self.latest_report();
        let mut enriched = raesir_backend::details::enrich_with_report(
            game,
            details,
            parent,
            &self.cache.join("details"),
            report.as_deref(),
        )?;
        self.attach_local_captures(&game.key, &mut enriched);
        Ok(enriched)
    }

    pub fn game_properties(
        &self,
        game: &LibraryGame,
    ) -> raesir_backend::game_props::GameProperties {
        let Some(report) = self.latest_report() else {
            return Default::default();
        };
        raesir_backend::game_props::load_properties(game, &report)
    }

    pub fn save_launch_options(&self, game: &LibraryGame, options: &str) -> Result<(), String> {
        let report = self
            .latest_report()
            .ok_or_else(|| "Game library is not loaded yet.".to_owned())?;
        raesir_backend::game_props::save_launch_options(game, &report, options)
    }

    pub fn game_notes(&self, game: &LibraryGame) -> raesir_backend::game_props::GameNotes {
        let Some(report) = self.latest_report() else {
            return Default::default();
        };
        raesir_backend::game_props::load_notes(game, &report, &self.data.join("notes"))
    }

    pub fn save_game_note(&self, game: &LibraryGame, text: &str) -> Result<(), String> {
        raesir_backend::game_props::save_note(game, text, &self.data.join("notes"))
    }

    pub fn game_captures(
        &self,
        game: &LibraryGame,
    ) -> Vec<raesir_backend::game_props::GameCapture> {
        let Some(report) = self.latest_report() else {
            return Vec::new();
        };
        raesir_backend::game_props::scan_captures(game, &report)
    }

    pub fn cached_live_stats(
        &self,
        appid: &str,
    ) -> Option<raesir_backend::details::live_stats::GameLiveStats> {
        lock(&self.live_stats_cache).get(appid).cloned()
    }

    pub fn live_stats(
        &self,
        appid: &str,
        force_refresh: bool,
    ) -> Result<raesir_backend::details::live_stats::GameLiveStats, String> {
        self.ready()?;
        if !force_refresh
            && let Some(cached) = self.cached_live_stats(appid)
            && raesir_backend::util::unix_now().saturating_sub(cached.fetched_at) < 300
        {
            return Ok(cached);
        }
        let fresh = raesir_backend::details::live_stats::fetch(appid, force_refresh)?;
        lock(&self.live_stats_cache).insert(appid.to_owned(), fresh.clone());
        Ok(fresh)
    }

    pub fn review_page(
        &self,
        appid: &str,
        query: &raesir_backend::details::reviews::Query,
        recent: bool,
        cursor: &str,
    ) -> Result<raesir_backend::details::reviews::Page, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return std::fs::read(self.data.join(if recent {
                "reviews-recent.json"
            } else {
                "reviews-main.json"
            }))
            .map_err(|e| e.to_string())
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()));
        }
        raesir_backend::details::reviews::fetch(appid, query, recent, cursor)
    }

    pub fn detail_media(&self, url: &str) -> Result<String, String> {
        self.ready()?;
        if Path::new(url).is_file() {
            return Ok(url.to_owned());
        }
        let mut game = raesir_backend::catalog::entry("media", url, "", vec![], "media");
        game.cover = Some(url.into());
        if self.fixture.is_some() && std::env::var_os("RAESIR_ARTWORK_NETWORK_FIXTURE").is_none() {
            if let Some(art) = artwork::cached(&game, &self.cache.join("artwork")) {
                return Ok(art.path);
            }
            return Path::new(url)
                .is_file()
                .then(|| url.to_owned())
                .ok_or("No local diagnostic image".into());
        }
        artwork::fetch(&game, &self.cache.join("artwork")).map(|art| art.path)
    }

    pub fn detail_viewer_media(&self, url: &str) -> Result<String, String> {
        self.ready()?;
        artwork::xbox_viewer_image(
            url,
            &self.cache.join("viewer-artwork"),
            self.fixture.is_none(),
        )
        .unwrap_or_else(|| self.detail_media(url))
    }

    pub fn cached_achievement_icon(&self, url: &str) -> Option<Arc<gpui::RenderImage>> {
        self.achievement_icons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(url)
            .cloned()
    }

    pub fn warm_achievement_icons(&self, stats: &raesir_backend::player_stats::PlayerStats) {
        let order = stats.highlights().into_iter().chain(
            stats
                .by_progress()
                .into_iter()
                .filter(|&i| stats.achievements[i].concealed()),
        );
        for index in order.take(512) {
            let _ = self.achievement_icon(&stats.achievements[index].icon, false);
        }
    }

    pub fn achievement_icon(
        &self,
        url: &str,
        download: bool,
    ) -> Result<Arc<gpui::RenderImage>, String> {
        if let Some(image) = self.cached_achievement_icon(url) {
            return Ok(image);
        }
        if url.is_empty() {
            return Err("No achievement icon".into());
        }
        let mut game = raesir_backend::catalog::entry("media", url, "", vec![], "media");
        game.cover = Some(url.into());
        let path = if Path::new(url).is_file() {
            url.to_owned()
        } else if let Some(art) = artwork::cached(&game, &self.cache.join("artwork")) {
            art.path
        } else if download {
            self.detail_media(url)?
        } else {
            return Err("Icon is not cached".into());
        };
        let mut pixels = image_codec::ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?
            .thumbnail(128, 128)
            .into_rgba8();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let image = Arc::new(gpui::RenderImage::new(vec![image_codec::Frame::new(
            pixels,
        )]));
        let mut icons = self
            .achievement_icons
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = icons.get(url) {
            return Ok(existing.clone());
        }
        if icons.len() >= 512
            && let Some(key) = icons.keys().next().cloned()
        {
            icons.remove(&key);
        }
        icons.insert(url.to_owned(), image.clone());
        Ok(image)
    }

    pub fn detail_animation(&self, url: &str) -> Result<String, String> {
        self.ready()?;
        raesir_backend::details::media::animation(
            url,
            &self.cache.join("animations"),
            self.fixture.is_none(),
        )
        .map(|p| p.to_string_lossy().into_owned())
    }

    fn ui(&self) -> &Mutex<serde_json::Map<String, serde_json::Value>> {
        self.ui.get_or_init(|| {
            Mutex::new(
                std::fs::read(self.data.join("native-ui.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default(),
            )
        })
    }

    pub fn zoom(&self) -> f32 {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("zoom")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(12., 22.))
            .unwrap_or(16.)
    }

    pub fn set_zoom(&self, zoom: f32) {
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("zoom".into(), serde_json::json!(zoom));
    }

    pub fn filters(&self) -> LibraryFilters {
        let ui = self.ui().lock().unwrap_or_else(|e| e.into_inner());
        let filters = &ui.get("filters").cloned().unwrap_or_default();
        let selection = |key: &str, max: u64, default| {
            filters[key]
                .as_u64()
                .filter(|v| *v <= max)
                .map(|v| v as u8)
                .unwrap_or(default)
        };
        let store = filters["store"]
            .as_str()
            .and_then(|name| crate::STORES.iter().position(|store| *store == name));
        let verification = filters["verification"].as_str().and_then(|key| {
            CompatibilityBadge::ALL
                .into_iter()
                .find(|badge| badge.key() == key)
        });
        LibraryFilters {
            status: selection("status", 2, 1),
            os: selection("os", 3, 0),
            store,
            access: selection("access", 4, 2),
            verification,
        }
    }

    pub fn set_filters(&self, filters: LibraryFilters) {
        self.ui().lock().unwrap_or_else(|e| e.into_inner()).insert(
            "filters".into(),
            serde_json::json!({
                "status": filters.status,
                "os": filters.os,
                "store": filters.store.and_then(|i| crate::STORES.get(i)),
                "access": filters.access,
                "verification": filters.verification.map(CompatibilityBadge::key),
            }),
        );
    }

    pub fn partition_choices(&self) -> HashMap<String, PartitionChoice> {
        let ui = self.ui().lock().unwrap_or_else(|e| e.into_inner());
        ui.get("partition_choices")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(id, value)| {
                let choice = match value.as_str()? {
                    "mount" => PartitionChoice::Mount,
                    "ignore" => PartitionChoice::Ignore,
                    _ => return None,
                };
                Some((id.clone(), choice))
            })
            .collect()
    }

    pub fn set_partition_choice(&self, id: &str, choice: Option<PartitionChoice>) -> bool {
        if !rememberable_partition(id) {
            return false;
        }
        let mut ui = self.ui().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(choice) = choice {
            let setting = ui
                .entry("partition_choices")
                .or_insert_with(|| serde_json::json!({}));
            if !setting.is_object() {
                *setting = serde_json::json!({});
            }
            let value = serde_json::Value::from(match choice {
                PartitionChoice::Mount => "mount",
                PartitionChoice::Ignore => "ignore",
            });
            setting
                .as_object_mut()
                .unwrap()
                .insert(id.into(), value.clone())
                != Some(value)
        } else {
            ui.get_mut("partition_choices")
                .and_then(serde_json::Value::as_object_mut)
                .and_then(|choices| choices.remove(id))
                .is_some()
        }
    }

    pub fn provider_preferences(
        &self,
    ) -> HashMap<raesir_backend::providers::ProviderId, raesir_backend::providers::ProviderPreference>
    {
        use raesir_backend::providers::{ProviderId, ProviderPreference};
        let ui = self.ui().lock().unwrap_or_else(|e| e.into_inner());
        ui.get("providers")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| {
                let id = ProviderId::from_id(key)?;
                let pref = serde_json::from_value::<ProviderPreference>(value.clone()).ok()?;
                Some((id, pref))
            })
            .collect()
    }

    pub fn visible_stores(&self) -> Vec<usize> {
        let statuses = self.provider_statuses();
        crate::STORES
            .iter()
            .enumerate()
            .filter(|(_, name)| {
                statuses
                    .iter()
                    .find(|status| status.id.id() == **name)
                    .is_some_and(|status| status.visible)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn set_provider_visible(
        &self,
        id: raesir_backend::providers::ProviderId,
        visible: bool,
    ) {
        let mut prefs = self.provider_preferences();
        prefs.entry(id).or_default().visible = Some(visible);
        self.write_provider_preferences(&prefs);
    }

    pub fn set_provider_path(
        &self,
        id: raesir_backend::providers::ProviderId,
        path: Option<String>,
    ) {
        let mut prefs = self.provider_preferences();
        let cleaned = path
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        prefs.entry(id).or_default().path = cleaned;
        self.write_provider_preferences(&prefs);
    }

    fn write_provider_preferences(
        &self,
        prefs: &HashMap<
            raesir_backend::providers::ProviderId,
            raesir_backend::providers::ProviderPreference,
        >,
    ) {
        let map: serde_json::Map<String, serde_json::Value> = prefs
            .iter()
            .filter_map(|(id, pref)| {
                serde_json::to_value(pref)
                    .ok()
                    .map(|value| (id.id().to_owned(), value))
            })
            .collect();
        self.ui()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("providers".into(), serde_json::Value::Object(map));
        self.invalidate_provider_statuses();
    }

    pub fn provider_statuses(&self) -> Vec<raesir_backend::providers::ProviderStatus> {
        if let Some(cached) = self
            .provider_statuses_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return cached;
        }
        let report = self.report.read().unwrap_or_else(|e| e.into_inner()).clone();
        let prefs = self.provider_preferences();
        let statuses =
            raesir_backend::providers::inspect_with_data(report.as_deref(), &prefs, Some(&self.data));
        *self
            .provider_statuses_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(statuses.clone());
        statuses
    }

    pub fn epic_v2_custom_path(&self) -> Option<PathBuf> {
        self.provider_preferences()
            .get(&raesir_backend::providers::ProviderId::EpicV2)
            .and_then(|pref| pref.path.as_deref())
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }

    pub fn gog_custom_path(&self) -> Option<PathBuf> {
        self.provider_preferences()
            .get(&raesir_backend::providers::ProviderId::Gog)
            .and_then(|pref| pref.path.as_deref())
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }

    pub fn gog_account(&self) -> Option<raesir_backend::gog::Account> {
        raesir_backend::gog::account(&self.data)
    }

    pub fn install_gog(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Client installation is disabled in the fixture profile".into());
        }
        let custom = self.gog_custom_path();
        raesir_backend::gog::tools::GOGDL.ensure(&self.data, custom.as_deref())?;
        if let Err(err) = raesir_backend::gog::tools::COMET.ensure(&self.data, None) {
            eprintln!("Comet download skipped during GOG setup: {err}");
        }
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn uninstall_gog(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Client removal is disabled in the fixture profile".into());
        }
        self.comet.stop_all();
        raesir_backend::gog::tools::GOGDL.uninstall_managed(&self.data)?;
        let _ = raesir_backend::gog::tools::COMET.uninstall_managed(&self.data);
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn sign_in_gog(
        &self,
        code: &str,
    ) -> Result<(raesir_backend::gog::Account, Arc<Report>), String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("GOG sign-in is disabled in the fixture profile".into());
        }
        let custom = self.gog_custom_path();
        let account = raesir_backend::gog::login_with_code(&self.data, custom.as_deref(), code)?;
        if let Err(err) = raesir_backend::gog::refresh_library(&self.data, custom.as_deref()) {
            eprintln!("GOG library refresh warning: {err}");
        }
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let report = self.scan_inventory(Vec::new());
        Ok((account, report))
    }

    pub fn sign_out_gog(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("GOG sign-out is disabled in the fixture profile".into());
        }
        self.comet.stop_all();
        raesir_backend::gog::logout(&self.data)?;
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn sync_comet_sessions(&self, running_keys: &std::collections::HashSet<String>) {
        self.comet.sync_active_games(running_keys);
    }

    fn prepare_gog_comet(&self, game: &LibraryGame) {
        if !raesir_backend::gog::is_logged_in(&self.data) {
            return;
        }
        let Some(install) = game
            .installations
            .iter()
            .find(|i| i.os == Os::host() && !i.path.is_empty())
        else {
            return;
        };
        if !raesir_backend::gog::is_windows_build(Path::new(&install.path), &game.id, None) {
            return;
        }
        let custom = self.gog_custom_path();
        let Some(login) = (match raesir_backend::gog::galaxy_login(&self.data, custom.as_deref()) {
            Ok(login) => login,
            Err(err) => {
                eprintln!("Comet login skipped for {}: {err}", game.title);
                return;
            }
        }) else {
            return;
        };
        #[cfg(target_os = "linux")]
        if let Some(ActionTarget::Command {
            program, args, env, ..
        }) = game.launch.as_ref().map(|a| &a.target)
        {
            let prefix = env
                .get("WINEPREFIX")
                .map(PathBuf::from)
                .or_else(|| env.get("STEAM_COMPAT_DATA_PATH").map(|d| PathBuf::from(d).join("pfx")));
            if let Some(prefix) = prefix {
                match raesir_backend::gog::comet::ensure_dummy_service(&self.data) {
                    Ok(dummy_dir) => {
                        let prefix_args: Vec<String> = if args.first().map(String::as_str) == Some("run") {
                            vec!["run".into()]
                        } else {
                            Vec::new()
                        };
                        if let Err(err) = raesir_backend::gog::comet::setup_wine_prefix_service(
                            &prefix,
                            program,
                            &prefix_args,
                            env,
                            &dummy_dir,
                        ) {
                            eprintln!("Wine GalaxyCommunication setup skipped for {}: {err}", game.title);
                        }
                    }
                    Err(err) => {
                        eprintln!("Comet dummy service setup skipped: {err}");
                    }
                }
            }
        }
        if let Err(err) = self.comet.ensure_for_game(&self.data, &game.key, &login, None) {
            eprintln!("Comet sidecar failed to start for {}: {err}", game.title);
        }
    }

    pub fn retro_account(&self) -> Option<raesir_backend::retroachievements::RetroAccount> {
        raesir_backend::retroachievements::load_account(&self.data)
    }

    pub fn sign_in_retro(
        &self,
        username: &str,
        password: &str,
        api_key: &str,
        hardcore: bool,
        sync_emulators: bool,
    ) -> Result<
        (
            raesir_backend::retroachievements::RetroAccount,
            Vec<raesir_backend::retroachievements::emulators::EmulatorSyncStatus>,
        ),
        String,
    > {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("RetroAchievements sign-in is disabled in the fixture profile".into());
        }
        raesir_backend::retroachievements::sign_in(
            &self.data,
            username,
            password,
            api_key,
            hardcore,
            sync_emulators,
        )
    }

    pub fn sign_out_retro(
        &self,
    ) -> Result<Vec<raesir_backend::retroachievements::emulators::EmulatorSyncStatus>, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("RetroAchievements sign-out is disabled in the fixture profile".into());
        }
        raesir_backend::retroachievements::sign_out(&self.data)
    }

    pub fn set_retro_hardcore(
        &self,
        hardcore: bool,
    ) -> Result<
        (
            raesir_backend::retroachievements::RetroAccount,
            Vec<raesir_backend::retroachievements::emulators::EmulatorSyncStatus>,
        ),
        String,
    > {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("RetroAchievements settings are disabled in the fixture profile".into());
        }
        raesir_backend::retroachievements::set_hardcore(&self.data, hardcore)
    }

    pub fn sync_retro_emulators(
        &self,
    ) -> Result<Vec<raesir_backend::retroachievements::emulators::EmulatorSyncStatus>, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Emulator sync is disabled in the fixture profile".into());
        }
        raesir_backend::retroachievements::sync_configured_emulators(&self.data)
    }

    pub fn probe_eac_setup(&self) -> Result<raesir_backend::eac_setup::EacReport, String> {
        raesir_backend::eac_setup::probe()
    }

    pub fn apply_eac_kernel_args(
        &self,
        report: &raesir_backend::eac_setup::EacReport,
    ) -> Result<String, String> {
        raesir_backend::eac_setup::apply_kernel_args(report)
    }

    pub fn reboot_host(&self, to_bios: bool) -> Result<(), String> {
        raesir_backend::eac_setup::reboot_host(to_bios)
    }

    pub fn install_epic_v2(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Client installation is disabled in the fixture profile".into());
        }
        raesir_backend::epic_v2::install()?;
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn uninstall_epic_v2(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Client removal is disabled in the fixture profile".into());
        }
        raesir_backend::epic_v2::uninstall()?;
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn sign_in_epic_v2(&self) -> Result<(bool, Option<Arc<Report>>), String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Epic Games v2 sign-in is disabled in the fixture profile".into());
        }
        let custom = self.epic_v2_custom_path();
        let signed_in = raesir_backend::epic_v2::sign_in(custom.as_deref())?;
        if signed_in {
            let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
            return Ok((true, Some(self.scan_inventory(Vec::new()))));
        }
        Ok((false, None))
    }

    pub fn sign_out_epic_v2(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Epic Games v2 sign-out is disabled in the fixture profile".into());
        }
        let custom = self.epic_v2_custom_path();
        raesir_backend::epic_v2::sign_out(custom.as_deref())?;
        Ok(self.scan_inventory(Vec::new()))
    }

    pub fn detect_emulators(&self) -> Vec<raesir_backend::emulation::DetectedEmulator> {
        raesir_backend::emulation::detect_emulators_with_data(
            &raesir_backend::emulation::SystemEnv,
            Some(&self.data),
        )
    }

    pub fn inspect_emulator_setups(
        &self,
    ) -> HashMap<String, raesir_backend::emulation::EmulatorSetupStatus> {
        raesir_backend::emulation::install_specs()
            .iter()
            .map(|spec| {
                (
                    spec.id.to_owned(),
                    raesir_backend::emulation::inspect_setup(&self.data, spec.id),
                )
            })
            .collect()
    }

    pub fn install_emulator(
        &self,
        def_id: &str,
    ) -> Result<raesir_backend::emulation::DetectedEmulator, String> {
        self.ready()?;
        raesir_backend::emulation::install_emulator(&self.data, def_id)
    }

    pub fn uninstall_emulator(&self, def_id: &str) -> Result<(), String> {
        self.ready()?;
        raesir_backend::emulation::uninstall_emulator(&self.data, def_id)
    }

    pub fn install_switch_keys(
        &self,
        paths: &[PathBuf],
    ) -> Result<raesir_backend::emulation::SwitchKeysReport, String> {
        self.ready()?;
        raesir_backend::emulation::install_switch_keys(paths)
    }

    pub fn install_switch_firmware(&self, path: &Path) -> Result<usize, String> {
        self.ready()?;
        raesir_backend::emulation::install_switch_firmware(path)
    }

    pub fn configure_emulator(
        &self,
        def_id: &str,
        deck_mode: bool,
        physical_abxy: bool,
    ) -> Result<Vec<String>, String> {
        self.ready()?;
        raesir_backend::emulation::configure_emulator(def_id, deck_mode, physical_abxy)
    }

    pub fn import_emulated_games(
        &self,
        def_id: &str,
        paths: &[PathBuf],
    ) -> Result<
        (
            raesir_backend::emulation::ImportGamesReport,
            Arc<Report>,
            Option<raesir_backend::emulation::SteamSyncReport>,
        ),
        String,
    > {
        self.ready()?;
        let imported = raesir_backend::emulation::import_games(&self.data, def_id, paths)?;
        let report = self.scan_inventory(Vec::new());
        let steam_sync = if raesir_backend::emulation::is_steam_deck() {
            raesir_backend::emulation::sync_emulated_to_steam(&self.cache, &report).ok()
        } else {
            None
        };
        Ok((imported, report, steam_sync))
    }

    pub fn sync_emulated_to_steam(
        &self,
    ) -> Result<raesir_backend::emulation::SteamSyncReport, String> {
        self.ready()?;
        let report = self
            .latest_report()
            .unwrap_or_else(|| self.scan_inventory(Vec::new()));
        raesir_backend::emulation::sync_emulated_to_steam(&self.cache, &report)
    }

    pub fn personal_games(
        &self,
    ) -> std::collections::BTreeMap<String, raesir_backend::sync::merge::PersonalGame> {
        raesir_backend::sync::load_personal_map(&self.data)
    }

    pub fn tierlists(
        &self,
    ) -> std::collections::BTreeMap<String, raesir_backend::sync::SyncTierlist> {
        raesir_backend::sync::load_tierlists(&self.data)
    }

    pub fn create_tierlist(
        &self,
        name: String,
        played_only: bool,
    ) -> Result<
        (
            raesir_backend::sync::SyncTierlist,
            std::collections::BTreeMap<String, raesir_backend::sync::SyncTierlist>,
        ),
        String,
    > {
        raesir_backend::sync::create_tierlist(&self.data, name, played_only)
    }

    pub fn rename_tierlist(
        &self,
        id: &str,
        name: String,
    ) -> Result<std::collections::BTreeMap<String, raesir_backend::sync::SyncTierlist>, String> {
        raesir_backend::sync::rename_tierlist(&self.data, id, name)
    }

    pub fn set_tierlist_entry(
        &self,
        id: &str,
        game_key: &str,
        grade: Option<&str>,
    ) -> Result<std::collections::BTreeMap<String, raesir_backend::sync::SyncTierlist>, String> {
        raesir_backend::sync::set_tierlist_entry(&self.data, id, game_key, grade)
    }

    pub fn delete_tierlist(
        &self,
        id: &str,
    ) -> Result<std::collections::BTreeMap<String, raesir_backend::sync::SyncTierlist>, String> {
        raesir_backend::sync::delete_tierlist(&self.data, id)
    }

    pub fn played_history_by_game(&self) -> (HashMap<String, u64>, HashMap<String, u64>) {
        let now = raesir_backend::util::unix_now();
        let mut playtimes: HashMap<String, u64> = HashMap::new();
        let mut last_played: HashMap<String, u64> = HashMap::new();
        for session in lock(&self.sessions).all_sessions_including_active(now) {
            *playtimes.entry(session.game_key.clone()).or_default() += session.duration_seconds;
            if session.ended_at > 0 {
                let slot = last_played.entry(session.game_key).or_default();
                *slot = (*slot).max(session.ended_at);
            }
        }
        if let Some(report) = self.latest_report() {
            let snapshots = raesir_backend::player_stats::library_playtime_snapshots(
                &report,
                &self.cache.join("player-stats"),
            );
            for snap in snapshots {
                if snap.playtime_seconds > 0 {
                    let slot = playtimes.entry(snap.game_key.clone()).or_default();
                    *slot = (*slot).max(snap.playtime_seconds);
                }
                if let Some(ts) = snap.last_played.filter(|&t| t > 0) {
                    let slot = last_played.entry(snap.game_key).or_default();
                    *slot = (*slot).max(ts);
                }
            }
        }
        (playtimes, last_played)
    }

    pub fn refresh_xbox_play_history(&self) -> usize {
        if self.fixture.is_some() {
            return 0;
        }
        raesir_backend::player_stats::refresh_xbox_play_history(
            &self.cache.join("player-stats"),
            false,
        )
    }

    pub fn update_personal_game(
        &self,
        game: &LibraryGame,
        mutate: impl FnOnce(&mut raesir_backend::sync::merge::PersonalGame),
    ) -> Result<std::collections::BTreeMap<String, raesir_backend::sync::merge::PersonalGame>, String>
    {
        let updated = raesir_backend::sync::update_personal_game(&self.data, game, mutate)?;
        if game.store == "steam"
            && let Some(report) = self.latest_report()
        {
            let _ = raesir_backend::steam::collections::push_personal_to_steam(&self.data, &report);
        }
        Ok(updated)
    }

    pub fn update_personal_bulk(
        &self,
        games: &[&LibraryGame],
        mutate: impl Fn(&mut raesir_backend::sync::merge::PersonalGame),
    ) -> Result<std::collections::BTreeMap<String, raesir_backend::sync::merge::PersonalGame>, String>
    {
        let updated = raesir_backend::sync::update_personal_bulk(&self.data, games, mutate)?;
        if games.iter().any(|g| g.store == "steam")
            && let Some(report) = self.latest_report()
        {
            let _ = raesir_backend::steam::collections::push_personal_to_steam(&self.data, &report);
        }
        Ok(updated)
    }

    pub fn sync_steam_collections(
        &self,
    ) -> Result<
        (
            std::collections::BTreeMap<String, raesir_backend::sync::merge::PersonalGame>,
            raesir_backend::steam::collections::SteamCollectionSyncReport,
        ),
        String,
    > {
        self.ready()?;
        let report = self
            .latest_report()
            .unwrap_or_else(|| self.scan_inventory(Vec::new()));
        let summary =
            raesir_backend::steam::collections::sync_with_personal(&self.data, &report)?;
        let personal = raesir_backend::sync::load_personal_map(&self.data);
        Ok((personal, summary))
    }

    pub fn cached_disk_size(&self, game: &LibraryGame) -> Option<u64> {
        let report = self.latest_report()?;
        if game.store == "steam" {
            raesir_backend::game_props::load_properties(game, &report).size_bytes
        } else {
            None
        }
    }

    pub fn sideload_store(&self) -> raesir_backend::sideload::SideloadStore {
        raesir_backend::sideload::load(&self.data)
    }

    pub fn find_sideload_game(&self, key: &str) -> Option<raesir_backend::sideload::SideloadGame> {
        raesir_backend::sideload::find_sideload_game(&self.data, key)
    }

    pub fn find_emulated_entry(
        &self,
        key: &str,
    ) -> Option<raesir_backend::sideload::EmulatedEditInfo> {
        raesir_backend::sideload::find_emulated_entry(&self.data, key)
    }

    fn refresh_sideload_report(&self) -> Result<Arc<Report>, String> {
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        self.ready()?;
        let mut report = self
            .report
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|r| (**r).clone())
            .unwrap_or_else(|| Report {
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
                catalog: Vec::new(),
                scanned_at: raesir_backend::util::unix_now(),
            });
        raesir_backend::sideload::hydrate_catalog(&self.data, &mut report.catalog);
        if self.fixture.is_none() {
            let _ = storage::write_json(&self.data.join("inventory.json"), &report);
        }
        Ok(self.set(report))
    }

    pub fn save_sideload_game(
        &self,
        game: raesir_backend::sideload::SideloadGame,
    ) -> Result<Arc<Report>, String> {
        raesir_backend::sideload::upsert_game(&self.data, game)?;
        self.refresh_sideload_report()
    }

    pub fn save_rom_folder(
        &self,
        folder: raesir_backend::sideload::RomFolder,
    ) -> Result<(Arc<Report>, usize), String> {
        let (_, count) = raesir_backend::sideload::upsert_rom_folder(&self.data, folder)?;
        let report = self.refresh_sideload_report()?;
        Ok((report, count))
    }

    pub fn remove_rom_folder(&self, folder_id: &str) -> Result<Arc<Report>, String> {
        raesir_backend::sideload::remove_rom_folder(&self.data, folder_id)?;
        self.refresh_sideload_report()
    }

    pub fn update_emulated_override(
        &self,
        rom_id: &str,
        override_entry: raesir_backend::sideload::RomOverride,
    ) -> Result<Arc<Report>, String> {
        raesir_backend::sideload::update_emulated_override(&self.data, rom_id, override_entry)?;
        self.refresh_sideload_report()
    }

    pub fn remove_sideload_or_emulated(&self, key: &str) -> Result<Arc<Report>, String> {
        raesir_backend::sideload::remove_entry(&self.data, key)?;
        self.refresh_sideload_report()
    }

    pub fn import_srm(
        &self,
        config_path: Option<PathBuf>,
    ) -> Result<(Arc<Report>, raesir_backend::sideload::SrmImportSummary), String> {
        let summary = raesir_backend::sideload::import_srm(&self.data, config_path.as_deref())?;
        let report = self.refresh_sideload_report()?;
        Ok((report, summary))
    }

    pub fn epic_v2_checkout_available(&self) -> bool {
        if !cfg!(target_os = "linux") {
            return false;
        }
        let custom = self.epic_v2_custom_path();
        raesir_backend::epic_v2::discover_launcher(custom.as_deref()).is_some()
            && raesir_backend::epic_v2::has_account(custom.as_deref())
    }

    pub fn steam_claim_available(&self) -> bool {
        !client_control::clients().is_empty()
    }

    pub fn claim_steam_free(
        &self,
        key: &str,
        appid: u32,
        install: bool,
    ) -> Result<Option<Arc<Report>>, String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Steam actions are disabled in the fixture profile".into());
        }
        let status = self.steam.status();
        let root = status
            .managed_root
            .or_else(|| status.clients.first().map(|c| c.root.clone()))
            .ok_or("No local Steam client was detected.")?;
        let operation = if install { "claim_install" } else { "claim" };
        match self.steam.control(&root, appid, operation, true) {
            Ok(steam_status) => {
                if install {
                    let library = steam_control::libraries(Path::new(&root))
                        .into_iter()
                        .find(|(index, _)| *index == steam_status.library)
                        .map(|(_, path)| path)
                        .unwrap_or_else(|| Path::new(&root).join("unavailable-library"));
                    self.steam_jobs
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(
                            key.into(),
                            SteamJob {
                                root,
                                library,
                                appid,
                                progress: Progress::starting(Operation::Install),
                                started: std::time::Instant::now(),
                            },
                        );
                }
                Ok(self.ownership().ok().flatten())
            }
            Err(steam_control::Error::Unavailable) => {
                let url = if install {
                    format!("steam://install/{appid}")
                } else {
                    format!("steam://addfreelicense/{appid}")
                };
                actions::dispatch(&ActionTarget::Url { url })?;
                Ok(None)
            }
            Err(error) => Err(error.message().into()),
        }
    }

    pub fn checkout_epic_v2(
        &self,
        namespace: &str,
        offer_id: &str,
    ) -> Result<(bool, Option<Arc<Report>>), String> {
        self.ready()?;
        if self.fixture.is_some() {
            return Err("Epic Games v2 checkout is disabled in the fixture profile".into());
        }
        let custom = self.epic_v2_custom_path();
        let purchased =
            raesir_backend::epic_v2::checkout_offer(custom.as_deref(), namespace, offer_id)?;
        if purchased {
            let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
            return Ok((true, Some(self.scan_inventory(Vec::new()))));
        }
        Ok((false, None))
    }

    pub fn search_stores(
        &self,
        query: &str,
        stores: &[String],
    ) -> Result<raesir_backend::store_search::SearchResponse, String> {
        self.ready()?;
        let report = self.latest_report();
        let providers = self.provider_statuses();
        Ok(raesir_backend::store_search::search(
            query,
            stores,
            Os::host(),
            report.as_deref(),
            &providers,
            &self.cache,
        ))
    }

    pub fn search_discounts(
        &self,
        query: &str,
        stores: &[String],
    ) -> Result<raesir_backend::store_search::SearchResponse, String> {
        self.ready()?;
        let report = self.latest_report();
        let providers = self.provider_statuses();
        Ok(raesir_backend::store_search::search_discounts(
            query,
            stores,
            Os::host(),
            report.as_deref(),
            &providers,
            &self.cache,
        ))
    }

    pub fn refine_store_eligibility(
        &self,
        item: &raesir_backend::store_search::StoreItem,
        tier: Option<raesir_backend::protondb::Tier>,
    ) -> raesir_backend::store_search::PurchaseEligibility {
        let report = self.latest_report();
        let providers = self.provider_statuses();
        raesir_backend::store_search::refine_eligibility_with_proton(
            item,
            Os::host(),
            tier,
            report.as_deref(),
            &providers,
            &self.cache,
        )
    }

    pub fn save_settings(&self) -> raesir_backend::saves::SaveSettings {
        raesir_backend::saves::load_settings(&self.data)
    }

    pub fn set_save_settings(&self, settings: &raesir_backend::saves::SaveSettings) -> Result<(), String> {
        raesir_backend::saves::save_settings(&self.data, settings)
    }

    pub fn ludusavi_status(&self) -> raesir_backend::saves::LudusaviStatus {
        let settings = self.save_settings();
        raesir_backend::saves::status(&self.data, &settings)
    }

    pub fn backup_game_saves(
        &self,
        game: &LibraryGame,
        download_if_missing: bool,
    ) -> raesir_backend::saves::BackupResult {
        let report = self.latest_report();
        raesir_backend::saves::backup_game(
            &self.data,
            game,
            report.as_deref(),
            download_if_missing,
        )
    }

    pub fn list_game_save_snapshots(
        &self,
        game: &LibraryGame,
    ) -> Result<(String, Vec<raesir_backend::saves::SaveSnapshot>), String> {
        raesir_backend::saves::list_snapshots(&self.data, game)
    }

    pub fn restore_game_save_snapshot(
        &self,
        game_name: &str,
        snapshot_name: Option<&str>,
    ) -> Result<raesir_backend::saves::RestoreResult, String> {
        raesir_backend::saves::restore_snapshot(&self.data, game_name, snapshot_name)
    }

    pub fn last_save_backup(
        &self,
        game_key: &str,
    ) -> Option<raesir_backend::saves::LastBackupRecord> {
        raesir_backend::saves::load_history(&self.data).remove(game_key)
    }

    pub fn sync_settings(&self) -> raesir_backend::sync::SyncSettings {
        raesir_backend::sync::load_settings(&self.data)
    }

    pub fn set_sync_settings(
        &self,
        settings: &raesir_backend::sync::SyncSettings,
    ) -> Result<(), String> {
        raesir_backend::sync::save_settings(&self.data, settings)
    }

    pub fn connect_sync_provider(
        &self,
        settings: &raesir_backend::sync::SyncSettings,
    ) -> Result<(), String> {
        let bin = raesir_backend::sync::rclone::ensure_binary(&self.data)?;
        let rclone = raesir_backend::sync::rclone::Rclone {
            bin,
            config: Some(raesir_backend::sync::rclone::config_path(&self.data)),
        };
        let folder = if settings.folder.trim().is_empty() {
            "Raesir"
        } else {
            settings.folder.trim()
        };
        rclone
            .connect(settings.provider, &settings.server, folder)
            .map_err(|e| e.to_string())
    }

    pub fn run_sync(&self) -> Result<raesir_backend::sync::SyncOutcome, String> {
        let report = self.latest_report();
        raesir_backend::sync::run_sync(&self.data, report.as_deref())
    }

    pub fn collection_backup_folder(&self) -> Option<PathBuf> {
        let backup = raesir_backend::backup::load_settings(&self.data);
        if !backup.folder.trim().is_empty() {
            return Some(PathBuf::from(backup.folder.trim()));
        }
        let sync = self.sync_settings();
        if sync.provider == raesir_backend::sync::rclone::Provider::Folder
            && !sync.folder.trim().is_empty()
        {
            return Some(
                PathBuf::from(sync.folder.trim()).join(raesir_backend::sync::BACKUPS_DIR),
            );
        }
        None
    }

    pub fn list_collection_backups(&self) -> Vec<raesir_backend::backup::snapshot::Info> {
        self.collection_backup_folder()
            .filter(|p| p.is_dir())
            .map(|p| raesir_backend::backup::snapshot::list(&p))
            .unwrap_or_default()
    }

    pub fn create_collection_backup(&self) -> Result<raesir_backend::backup::RunOutcome, String> {
        let mut cfg = raesir_backend::backup::load_settings(&self.data);
        if cfg.folder.trim().is_empty()
            && let Some(folder) = self.collection_backup_folder()
        {
            let _ = std::fs::create_dir_all(&folder);
            cfg.folder = folder.to_string_lossy().into_owned();
            raesir_backend::backup::save_settings(&self.data, &cfg)?;
        }
        let outcome = raesir_backend::backup::run_now(&self.data, true);
        if let Some(err) = outcome.error {
            return Err(err);
        }
        Ok(outcome)
    }

    pub fn run_scheduled_backup_if_due(&self) -> raesir_backend::backup::RunOutcome {
        if self.fixture.is_some() {
            return Default::default();
        }
        raesir_backend::backup::run_now(&self.data, false)
    }

    pub fn restore_collection_backup(
        &self,
        snapshot_dir: &Path,
    ) -> Result<raesir_backend::backup::restore::Restored, String> {
        let safety = self.collection_backup_folder();
        raesir_backend::backup::restore::restore(
            &self.data,
            snapshot_dir,
            &raesir_backend::backup::Part::ALL,
            safety.as_deref(),
        )
    }

    pub fn record_game_session(
        &self,
        game: &LibraryGame,
        started_at: &str,
        ended_at: &str,
        duration_seconds: u64,
    ) {
        if self.fixture.is_some() {
            return;
        }
        let _ = raesir_backend::sync::record_session(
            &self.data,
            game,
            started_at,
            ended_at,
            duration_seconds,
        );
    }

    pub fn scan_storage(&self) -> raesir_backend::disk_storage::StorageInventory {
        let report = self.latest_report();
        raesir_backend::disk_storage::scan(&self.data, &self.cache, report.as_deref())
    }

    pub fn clean_storage_leftovers(
        &self,
        inventory: &raesir_backend::disk_storage::StorageInventory,
    ) -> raesir_backend::disk_storage::clean::CleanResult {
        raesir_backend::disk_storage::clean_all_leftovers(inventory)
    }

    pub fn remove_storage_item(
        &self,
        item: &raesir_backend::disk_storage::StorageItem,
    ) -> Result<raesir_backend::disk_storage::clean::CleanResult, String> {
        let home = raesir_backend::platform::home();
        raesir_backend::disk_storage::clean::remove_item(item, home.as_deref(), None)
    }

    pub fn run_move_game(
        &self,
        game: &LibraryGame,
        new_parent: &Path,
    ) -> Result<PathBuf, String> {
        self.maintenance.run_move(&self.data, game, new_parent)
    }

    pub fn run_verify_game(&self, game: &LibraryGame) -> Result<String, String> {
        self.maintenance.run_verify(game)
    }

    pub fn resume_interrupted_move(&self) -> Option<Result<(String, PathBuf), String>> {
        if self.fixture.is_some() {
            return None;
        }
        raesir_backend::moves::resume_interrupted_move(&self.data, &|_, _| {})
    }

    pub fn save_ui(&self) {
        let _save = self.ui_save.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ui) = self.ui.get() else { return };
        let snapshot = ui.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let _ = storage::write_json(&self.data.join("native-ui.json"), &snapshot);
    }

    pub fn replay_config(&self) -> raesir_backend::replay::config::ReplayConfig {
        self.replay.config()
    }

    pub fn set_replay_config(
        &self,
        config: raesir_backend::replay::config::ReplayConfig,
    ) -> Result<(), String> {
        self.replay.update_config(config)
    }

    pub fn detect_replay_capability(&self) -> raesir_backend::replay::backend::BackendCapability {
        self.replay.detect()
    }

    pub fn cached_replay_capability(
        &self,
    ) -> Option<raesir_backend::replay::backend::BackendCapability> {
        self.replay.cached_capability()
    }

    pub fn replay_status(&self) -> raesir_backend::replay::backend::ReplayStatus {
        self.replay.status()
    }

    pub fn set_replay_overlay_open(&self, open: bool) {
        self.replay.set_overlay_open(open);
    }

    pub fn set_replay_disabled_for_session(&self, disabled: bool) {
        self.replay.set_disabled_for_session(disabled);
    }

    pub fn sync_replay_for_game(
        &self,
        active: Option<raesir_backend::replay::backend::ActiveSession>,
    ) {
        let audio_names = active
            .as_ref()
            .map(|a| raesir_backend::overlay::audio::game_audio_names(&a.pids))
            .unwrap_or_default();
        self.replay.sync_active_game(active, &audio_names);
    }

    pub fn save_instant_replay(&self) -> Result<raesir_backend::replay::SavedReplay, String> {
        self.replay.save_replay()
    }

    pub fn take_game_screenshot(
        &self,
        game_key: &str,
        game_title: &str,
    ) -> Result<raesir_backend::replay::library::GameCapture, String> {
        let save_root = self
            .replay_config()
            .options
            .resolved_save_dir(&self.data);
        raesir_backend::overlay::linux_tools::take_screenshot(
            &self.data,
            &save_root,
            game_key,
            game_title,
        )
    }

    pub fn replay_game_notes(&self, game_key: &str) -> Vec<raesir_backend::replay::library::GameNote> {
        raesir_backend::replay::library::notes_for_game(&self.data, game_key)
    }

    pub fn add_game_note(
        &self,
        game_key: &str,
        text: &str,
    ) -> Result<raesir_backend::replay::library::GameNote, String> {
        raesir_backend::replay::library::add_note(&self.data, game_key, text)
    }

    pub fn delete_game_note(&self, note_id: &str) -> Result<(), String> {
        raesir_backend::replay::library::delete_note(&self.data, note_id)
    }

    pub fn overlay_config(&self) -> raesir_backend::overlay::config::OverlayConfig {
        lock(&self.overlay_config).clone()
    }

    pub fn set_overlay_config(
        &self,
        config: raesir_backend::overlay::config::OverlayConfig,
    ) -> Result<(), String> {
        let cleaned = config.sanitized();
        cleaned.save(&self.data)?;
        *lock(&self.overlay_config) = cleaned;
        Ok(())
    }

    pub fn social_snapshot(&self) -> raesir_backend::steam::social::SocialSnapshot {
        self.social.snapshot()
    }

    pub fn drain_social_notifications(
        &self,
    ) -> Vec<raesir_backend::steam::social::SocialNotification> {
        self.social.drain_notifications()
    }

    pub fn social_refresh(&self) {
        self.social.refresh();
    }

    pub fn social_mark_read(&self, friend_id: u64) {
        self.social.mark_chat_read(friend_id);
    }

    pub fn social_ack_read(&self, friend_id: u64) {
        self.social.ack_chat_read(friend_id);
    }

    pub fn social_set_active_chat(&self, friend_id: Option<u64>) {
        self.social.set_active_chat(friend_id);
    }

    pub fn social_dismiss_invite(&self, invite_id: &str) {
        self.social.dismiss_invite(invite_id);
    }

    pub fn social_start_steam(&self) -> Result<(), String> {
        self.ready()?;
        self.social.start_steam_background()
    }

    pub fn social_set_status(
        &self,
        state: raesir_backend::steam::social::PersonaState,
    ) -> Result<(), String> {
        self.ready()?;
        self.social.set_persona_state(state)
    }

    pub fn social_send_message(&self, friend_id: u64, text: &str) -> Result<(), String> {
        self.ready()?;
        self.social.send_message(friend_id, text)
    }

    pub fn social_join_friend(
        &self,
        friend_id: u64,
        running_appids: &[u32],
    ) -> Result<(), String> {
        self.ready()?;
        self.social.join_friend(friend_id, running_appids)
    }

    pub fn social_accept_invite(
        &self,
        invite_id: &str,
        running_appids: &[u32],
    ) -> Result<(), String> {
        self.ready()?;
        self.social.accept_invite(invite_id, running_appids)
    }

    pub fn social_invite_friend(&self, friend_id: u64) -> Result<(), String> {
        self.ready()?;
        self.social.invite_friend(friend_id)
    }

    pub fn begin_closing(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.steam.closing.store(true, Ordering::SeqCst);
        self.mounts.begin_closing();
    }

    pub fn lan_share_status(&self) -> raesir_backend::lan_share::LanShareStatus {
        self.lan_share.status()
    }

    pub fn set_lan_share_enabled(
        &self,
        enabled: bool,
    ) -> Result<raesir_backend::lan_share::LanShareStatus, String> {
        if enabled {
            self.lan_share.start()
        } else {
            self.lan_share.stop();
            Ok(self.lan_share.status())
        }
    }

    pub fn set_lan_share_dir(
        &self,
        path: PathBuf,
    ) -> Result<raesir_backend::lan_share::LanShareStatus, String> {
        self.lan_share.set_share_dir(path)
    }

    pub fn set_lan_share_port(
        &self,
        port: u16,
    ) -> Result<raesir_backend::lan_share::LanShareStatus, String> {
        self.lan_share.set_port(port)
    }

    pub fn add_lan_share_snippet(
        &self,
        label: String,
        text: String,
    ) -> Result<raesir_backend::lan_share::ShareSnippet, String> {
        self.lan_share.add_snippet(label, text)
    }

    pub fn remove_lan_share_snippet(&self, id: &str) -> Result<bool, String> {
        self.lan_share.remove_snippet(id)
    }

    pub fn list_lan_share_files(&self) -> Vec<raesir_backend::lan_share::SharedFileEntry> {
        self.lan_share.list_share_files()
    }

    pub fn take_lan_share_library_dirty(&self) -> bool {
        self.lan_share.take_library_dirty()
    }

    pub fn set_lan_share_exec_mode(
        &self,
        mode: raesir_backend::lan_share::ExecMode,
    ) -> Result<raesir_backend::lan_share::LanShareStatus, String> {
        self.lan_share.set_exec_mode(mode)
    }

    pub fn set_lan_share_session_only(
        &self,
        session_only: bool,
    ) -> Result<raesir_backend::lan_share::LanShareStatus, String> {
        self.lan_share.set_session_only(session_only)
    }

    pub fn pending_lan_share_commands(&self) -> Vec<raesir_backend::lan_share::CommandJob> {
        self.lan_share.pending_commands()
    }

    pub fn approve_lan_share_command(&self, id: &str) -> bool {
        self.lan_share.approve_command(id)
    }

    pub fn deny_lan_share_command(&self, id: &str) -> bool {
        self.lan_share.deny_command(id)
    }

    pub fn shutdown(&self) -> Result<(), String> {
        let _guard = self.cleanup.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.begin_closing();
        self.lan_share.shutdown();
        self.replay.shutdown();
        self.social.shutdown();
        raesir_backend::overlay::linux_tools::restore_mangohud_config();
        self.save_ui();
        let _ = lock(&self.sessions).checkpoint_all(raesir_backend::util::unix_now());
        self.comet.stop_all();
        self.epic.shutdown();
        let steam = self.steam.stop();
        let mounts = self.mounts.shutdown();
        let errors: Vec<_> = [steam, mounts]
            .into_iter()
            .filter_map(Result::err)
            .collect();
        if errors.is_empty() {
            self.closed.store(true, Ordering::SeqCst);
            Ok(())
        } else {
            self.closing.store(false, Ordering::SeqCst);
            self.steam.closing.store(false, Ordering::SeqCst);
            self.epic.resume();
            self.mounts.resume();
            Err(errors.join("\n"))
        }
    }
}

fn mod_test_args() -> Result<Vec<String>, String> {
    // The fixture passes a JSON argv array, avoiding another shell parser.
    std::env::var("RAESIR_MODS_TEST_ARGS").map_or_else(
        |_| Ok(Vec::new()),
        |s| serde_json::from_str(&s).map_err(|e| e.to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_download_progress_wins_over_a_stale_queued_manifest_and_waits_for_commit() {
        let queued = Progress {
            phase: Phase::Queued,
            ..Progress::starting(Operation::Install)
        };
        let live = Progress {
            phase: Phase::Downloading,
            percent: Some(45),
            ..queued.clone()
        };
        assert_eq!(
            merge_download_progress(Some(live.clone()), queued.clone()),
            live
        );
        let complete = Progress {
            phase: Phase::Complete,
            percent: None,
            ..queued.clone()
        };
        let committing = merge_download_progress(Some(complete.clone()), queued.clone());
        assert_eq!(committing.phase, Phase::Installing);
        assert_eq!(committing.percent, Some(100));
        assert_eq!(
            merge_download_progress(Some(complete.clone()), complete.clone()).phase,
            Phase::Complete
        );
        let lost_drive = Progress {
            phase: Phase::Failed,
            error: Some(steam_control::Error::Disk),
            ..queued
        };
        assert_eq!(
            merge_download_progress(Some(complete), lost_drive.clone()),
            lost_drive
        );
    }

    fn fixture(dir: &Path) -> Backend {
        let mut backend = Arc::try_unwrap(Backend::new()).ok().unwrap();
        backend.data = dir.join("data");
        backend.cache = dir.join("cache");
        backend.mod_manager = raesir_backend::mods::Manager::new(&backend.data, &backend.cache);
        backend.proton = raesir_backend::proton::ProtonManager::with_system_scan(&backend.data, false);
        backend.mangohud = raesir_backend::mangohud::MangoHudStore::new(&backend.data);
        backend.tuning = raesir_backend::launch_tuning::TuningStore::new(&backend.data);
        backend.downloads = raesir_backend::downloads::Manager::new(&backend.data);
        backend.client_downloads = raesir_backend::client_downloads::Manager::new(&backend.data);
        backend.epic_v2_downloads =
            raesir_backend::epic_v2::downloads::Manager::new(&backend.data);
        backend.sessions = Mutex::new(raesir_backend::game_sessions::SessionStore::load(
            &backend.data,
        ));
        backend.replay = raesir_backend::replay::Manager::new(&backend.data);
        backend.social = raesir_backend::steam::social::SocialManager::new(&backend.data, &backend.cache);
        backend.lan_share =
            raesir_backend::lan_share::Manager::new_with_autostart(backend.data.clone(), false);
        backend.overlay_config =
            Mutex::new(raesir_backend::overlay::config::OverlayConfig::load(&backend.data));
        let path = dir.join("library.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "host_os": "linux", "games": [], "libraries": [], "volumes": [],
                "warnings": [], "owned_account": null, "catalog": []
            }))
            .unwrap(),
        )
        .unwrap();
        backend.fixture = Some(path);
        backend
    }

    #[test]
    fn fixture_refresh_is_read_only_and_cannot_launch_clients_or_mount() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        assert!(backend.cached().unwrap().is_some());
        assert!(backend.scan().unwrap().catalog.is_empty());
        assert!(backend.ownership().unwrap().is_none());
        assert!(backend.epic_profiles().is_empty());
        assert!(
            backend
                .action("steam:1", "launch")
                .unwrap_err()
                .contains("fixture")
        );
        assert!(
            backend
                .mount("fixture", true)
                .unwrap_err()
                .contains("fixture")
        );
        backend.shutdown().unwrap();
        backend.shutdown().unwrap();
        assert!(backend.scan().is_err());
        assert!(!backend.data.exists());
    }

    #[test]
    fn text_zoom_round_trips_and_invalid_settings_keep_a_readable_default() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        backend.set_zoom(19.);
        backend.save_ui();
        assert_eq!(fixture(dir.path()).zoom(), 19.);
        backend.set_zoom(999.);
        backend.save_ui();
        assert_eq!(fixture(dir.path()).zoom(), 22.);
        std::fs::write(backend.data.join("native-ui.json"), b"bad json").unwrap();
        assert_eq!(fixture(dir.path()).zoom(), 16.);
    }

    #[test]
    fn game_preferences_persist_without_replacing_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        assert!(backend.automatic_game_updates());
        assert!(!backend.exit_with_game());
        assert!(!backend.console_on_connect());
        backend.set_zoom(19.);
        backend.set_automatic_game_updates(false);
        backend.set_exit_with_game(true);
        backend.set_console_on_connect(true);
        backend.save_ui();
        let reopened = fixture(dir.path());
        assert!(!reopened.automatic_game_updates());
        assert!(reopened.exit_with_game());
        assert!(reopened.console_on_connect());
        assert_eq!(reopened.zoom(), 19.);
        reopened.set_automatic_game_updates(true);
        reopened.set_exit_with_game(false);
        reopened.set_console_on_connect(false);
        reopened.save_ui();
        let reopened = fixture(dir.path());
        assert!(reopened.automatic_game_updates());
        assert!(!reopened.exit_with_game());
        assert!(!reopened.console_on_connect());
    }

    #[test]
    fn filters_restore_by_store_name_and_share_settings_with_zoom() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let defaults = LibraryFilters {
            status: 1,
            os: 0,
            store: None,
            access: 2,
            verification: None,
        };
        assert_eq!(backend.filters(), defaults);
        assert!(!backend.always_show_drive_filter());
        assert!(!backend.always_show_linux_compatibility());
        backend.set_always_show_drive_filter(true);
        backend.set_always_show_linux_compatibility(true);
        backend.set_zoom(19.);
        let selected = LibraryFilters {
            status: 2,
            os: 3,
            store: Some(3),
            access: 4,
            verification: Some(CompatibilityBadge::Sick),
        };
        backend.set_filters(selected);
        backend.save_ui();
        let restored = fixture(dir.path());
        assert_eq!(restored.filters(), selected);
        assert!(restored.always_show_drive_filter());
        assert!(restored.always_show_linux_compatibility());
        assert_eq!(restored.zoom(), 19.);
        restored.set_zoom(20.);
        restored.save_ui();
        assert_eq!(fixture(dir.path()).filters(), selected);
        let cleared = LibraryFilters {
            status: 0,
            os: 2,
            access: 0,
            ..defaults
        };
        restored.set_filters(cleared);
        restored.save_ui();
        assert_eq!(fixture(dir.path()).filters(), cleared);
        assert_eq!(fixture(dir.path()).zoom(), 20.);
        std::fs::write(
            backend.data.join("native-ui.json"),
            br#"{"filters":{"status":99,"os":-1,"store":"unknown","verification":"unknown"}}"#,
        )
        .unwrap();
        assert_eq!(fixture(dir.path()).filters(), defaults);
        std::fs::write(
            backend.data.join("native-ui.json"),
            br#"{"filters":{"status":0,"os":2,"store":"ubisoft"}}"#,
        )
        .unwrap();
        assert_eq!(
            fixture(dir.path()).filters(),
            LibraryFilters {
                status: 0,
                os: 2,
                store: crate::STORES.iter().position(|store| *store == "ubisoft"),
                ..defaults
            }
        );
    }

    #[test]
    fn remember_persists_choices_for_individual_partition_ids() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        backend.set_zoom(19.);
        assert!(backend.set_partition_choice("windows-uuid", Some(PartitionChoice::Mount)));
        assert!(backend.set_partition_choice("linux-uuid", Some(PartitionChoice::Ignore)));
        assert!(!backend.set_partition_choice("/dev/sda1", Some(PartitionChoice::Mount)));
        backend.save_ui();

        let reopened = fixture(dir.path());
        let choices = reopened.partition_choices();
        assert_eq!(choices.len(), 2);
        assert!(choices.get("windows-uuid") == Some(&PartitionChoice::Mount));
        assert!(choices.get("linux-uuid") == Some(&PartitionChoice::Ignore));
        assert!(reopened.set_partition_choice("windows-uuid", None));
        reopened.save_ui();
        let reopened = fixture(dir.path());
        assert!(!reopened.partition_choices().contains_key("windows-uuid"));
        assert!(reopened.partition_choices().contains_key("linux-uuid"));
        assert_eq!(reopened.zoom(), 19.);
    }

    #[test]
    fn provider_preferences_persist_visibility_and_custom_paths() {
        use raesir_backend::providers::ProviderId;
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let ubisoft_index = crate::STORES
            .iter()
            .position(|store| *store == "ubisoft")
            .unwrap();
        assert!(!backend.visible_stores().contains(&ubisoft_index));

        backend.set_provider_visible(ProviderId::EpicV2, false);
        backend.set_provider_path(ProviderId::EpicV2, Some("/custom/eglv2".into()));
        backend.save_ui();

        let reopened = fixture(dir.path());
        let prefs = reopened.provider_preferences();
        assert_eq!(prefs[&ProviderId::EpicV2].visible, Some(false));
        assert_eq!(
            prefs[&ProviderId::EpicV2].path.as_deref(),
            Some("/custom/eglv2")
        );
        let epic_v2_index = crate::STORES
            .iter()
            .position(|store| *store == "epic_v2")
            .unwrap();
        assert!(!reopened.visible_stores().contains(&epic_v2_index));

        reopened.set_provider_visible(ProviderId::EpicV2, true);
        reopened.set_provider_path(ProviderId::EpicV2, None);
        reopened.save_ui();

        let reopened = fixture(dir.path());
        assert!(reopened.visible_stores().contains(&epic_v2_index));
        assert_eq!(reopened.provider_preferences()[&ProviderId::EpicV2].path, None);
    }

    #[test]
    fn remembers_mount_failures_and_clears_them_after_a_successful_retry() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let mut volumes = ["denied", "success", "ignored", "new", "mounted"].map(|id| Volume {
            id: id.into(),
            device: format!("/dev/{id}"),
            filesystem: "ntfs".into(),
            ..Volume::default()
        });
        volumes[4].mountpoints.push("/media/fixture".into());
        let choices = HashMap::from([
            ("denied".into(), PartitionChoice::Mount),
            ("success".into(), PartitionChoice::Mount),
            ("ignored".into(), PartitionChoice::Ignore),
            ("mounted".into(), PartitionChoice::Mount),
        ]);
        assert!(backend.partition_mount_failures().is_empty());
        let warnings = backend.apply_remembered_mounts(&volumes, &choices, |id| match id {
            "denied" => Err("Permission denied".into()),
            "success" => Ok(()),
            _ => panic!("unexpected mount attempt for {id}"),
        });
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            backend.partition_mount_failures(),
            HashMap::from([("denied".into(), "Permission denied".into())])
        );
        assert!(
            backend
                .apply_remembered_mounts(&volumes, &choices, |id| {
                    panic!("unexpected second mount attempt for {id}")
                })
                .is_empty()
        );
        backend.record_partition_mount("denied", &Ok(()));
        assert!(backend.partition_mount_failures().is_empty());
    }

    #[test]
    fn cached_achievement_icons_are_ready_before_publishing_stats_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let path = dir.path().join("achievement.png");
        image_codec::RgbaImage::from_pixel(64, 64, image_codec::Rgba([40, 80, 120, 255]))
            .save(&path)
            .unwrap();
        let url = path.to_string_lossy().into_owned();
        let stats = raesir_backend::player_stats::PlayerStats {
            achievements: vec![raesir_backend::player_stats::Achievement {
                icon: url.clone(),
                ..Default::default()
            }],
            ..Default::default()
        };
        backend.warm_achievement_icons(&stats);
        let first = backend.cached_achievement_icon(&url).unwrap();
        std::fs::remove_file(path).unwrap();
        let second = backend.achievement_icon(&url, false).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }
    #[test]
    fn existing_artwork_cache_with_img_extension_decodes_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let path = dir.path().join("existing-cache.img");
        image_codec::RgbImage::from_pixel(8, 12, image_codec::Rgb([40, 80, 120]))
            .save_with_format(&path, image_codec::ImageFormat::Jpeg)
            .unwrap();
        let mut game =
            raesir_backend::catalog::entry("steam", "1", "Cached game", vec![], "fixture");
        game.cover = Some(path.to_string_lossy().into_owned());
        let ready = crate::artwork::load(&backend, &game).unwrap();
        let image = ready.poster.as_ref().unwrap();
        assert_eq!(image.frame_count(), 1);
        assert!(!image.as_bytes(0).unwrap().is_empty());
        let again = crate::artwork::load(&backend, &game).unwrap();
        assert_eq!(ready.card.as_bytes(0), again.card.as_bytes(0));
    }

    #[test]
    fn cached_snapshot_omits_unmounted_volumes_until_live_scan() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = fixture(dir.path());
        backend.fixture = None;
        let report = Report {
            host_os: Os::Linux,
            games: Vec::new(),
            libraries: Vec::new(),
            volumes: vec![
                Volume {
                    id: "stale-unmounted".into(),
                    device: "/dev/sdb1".into(),
                    filesystem: "ntfs".into(),
                    ..Volume::default()
                },
                Volume {
                    id: "host-mounted".into(),
                    device: "/dev/nvme0n1p2".into(),
                    filesystem: "btrfs".into(),
                    mounted: true,
                    ..Volume::default()
                },
                Volume {
                    id: "visible-mount".into(),
                    device: "/dev/nvme0n1p3".into(),
                    filesystem: "ext4".into(),
                    mountpoints: vec!["/mnt/games".into()],
                    ..Volume::default()
                },
            ],
            linux_systems: Vec::new(),
            warnings: Vec::new(),
            owned_account: None,
            owned_source: String::new(),
            epic: Default::default(),
            ea: Default::default(),
            catalog: Vec::new(),
            scanned_at: 0,
        };
        storage::write_json(&backend.data.join("inventory.json"), &report).unwrap();
        let cached = backend.cached().unwrap().unwrap();
        let ids: Vec<&str> = cached.volumes.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["host-mounted", "visible-mount"]);
    }

    #[test]
    fn remembered_mod_details_caches_entries_separately_from_games() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let game = raesir_backend::catalog::entry("steam", "42", "Sample", vec![], "fixture");
        let game_details = raesir_backend::details::Details {
            key: game.key.clone(),
            title: "Game title".into(),
            ..Default::default()
        };
        let mod_details = raesir_backend::details::Details {
            key: format!("{}:author-mod", game.key),
            title: "Mod title".into(),
            ..Default::default()
        };
        let mod_key = page_key(&game);
        let stored_game = backend.remember_details(&game, game_details);
        let stored_mod = backend.remember_mod_details(&mod_key, mod_details);
        let recalled_game = backend.remembered_details(&game).unwrap();
        let recalled_mod = backend.remembered_mod_details(&mod_key).unwrap();
        assert!(Arc::ptr_eq(&stored_game, &recalled_game));
        assert!(Arc::ptr_eq(&stored_mod, &recalled_mod));
        assert_eq!(recalled_game.title, "Game title");
        assert_eq!(recalled_mod.title, "Mod title");
    }

    #[test]
    fn desktop_integration_preferences_default_to_opt_in_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        assert!(!backend.close_to_tray());
        assert!(!backend.start_with_system());
        assert_eq!(backend.dismissed_app_update(), None);

        backend.set_close_to_tray(true);
        backend.set_start_with_system(true);
        backend.set_dismissed_app_update(Some("0.3.0"));
        backend.set_app_update_etag(Some("\"etag-123\""));
        backend.record_launched_game("steam:400");
        backend.record_launched_game("epic:hades");
        backend.record_launched_game("steam:400");
        backend.save_ui();

        let reopened = fixture(dir.path());
        assert!(reopened.close_to_tray());
        assert!(reopened.start_with_system());
        assert_eq!(reopened.dismissed_app_update().as_deref(), Some("0.3.0"));
        assert_eq!(reopened.app_update_etag().as_deref(), Some("\"etag-123\""));
        assert_eq!(
            reopened.recent_launched_games(),
            vec!["steam:400".to_owned(), "epic:hades".to_owned()]
        );
    }

    #[test]
    fn shortcut_icon_png_produces_256px_square_valid_for_windows_ico() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let cover = dir.path().join("cover.jpg");
        image_codec::RgbImage::from_pixel(600, 900, image_codec::Rgb([30, 120, 90]))
            .save_with_format(&cover, image_codec::ImageFormat::Jpeg)
            .unwrap();
        let mut game = raesir_backend::catalog::entry("steam", "400", "Portal", vec![], "fixture");
        game.cover = Some(cover.to_string_lossy().into_owned());
        let png = backend.shortcut_icon_png(&game).unwrap();
        let ico = raesir_backend::shortcuts::ico_from_png(&png).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(&ico[6..8], &[0, 0]); // 256x256
    }

    #[test]
    fn local_sessions_merge_into_player_stats_and_power_aggregations() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let now = raesir_backend::util::unix_now();
        let mut seeded = raesir_backend::game_sessions::SessionStore::load(&data_dir);
        seeded
            .record_completed(raesir_backend::game_sessions::PlaySession {
                id: "s1".into(),
                game_key: "steam:55".into(),
                title: "Hollow Knight".into(),
                started_at: now.saturating_sub(3600),
                ended_at: now.saturating_sub(1800),
                duration_seconds: 1800,
                imported: false,
            })
            .unwrap();

        let backend = fixture(dir.path());
        let game =
            raesir_backend::catalog::entry("steam", "55", "Hollow Knight", vec![], "fixture");
        let stats = backend.player_stats(&game, false);
        assert_eq!(stats.playtime_seconds, Some(1800));

        let history = backend.game_session_history("steam:55", 10);
        assert_eq!(history.session_count, 1);
        assert_eq!(history.total_seconds, 1800);

        let today = raesir_backend::game_sessions::today_utc();
        let year = raesir_backend::game_sessions::date_year(today);
        backend.set_yearly_goal_target(year, Some(5));
        assert!(backend.toggle_beaten_game(year, "steam:55"));
        assert!(backend.is_beaten(year, "steam:55"));

        let period = backend.period_stats(
            raesir_backend::game_sessions::StatsPeriod::Year,
            today,
            &HashMap::new(),
        );
        assert_eq!(period.total_seconds, 1800);
        assert_eq!(period.yearly_goal.as_ref().unwrap().target, 5);
        assert_eq!(period.yearly_goal.as_ref().unwrap().beaten_count, 1);

        let review = backend.year_in_review(year, &HashMap::new());
        assert_eq!(review.total_seconds, 1800);
        assert_eq!(review.beaten_count, 1);
        assert_eq!(review.goal_target, Some(5));
    }

    #[test]
    fn store_playtime_populates_stats_and_year_in_review_without_double_counting() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let now = raesir_backend::util::unix_now();
        let mut seeded = raesir_backend::game_sessions::SessionStore::load(&data_dir);
        seeded
            .record_completed(raesir_backend::game_sessions::PlaySession {
                id: "local-1".into(),
                game_key: "steam:10".into(),
                title: "Hades".into(),
                started_at: now.saturating_sub(3600),
                ended_at: now.saturating_sub(1800),
                duration_seconds: 1800,
                imported: false,
            })
            .unwrap();

        let mut g1 = raesir_backend::catalog::entry("steam", "10", "Hades", vec![], "fixture");
        g1.steam_play_history = Some(raesir_backend::model::SteamPlayHistory {
            minutes_played: Some(120),
            last_played: Some(now.saturating_sub(600)),
        });
        let mut g2 = raesir_backend::catalog::entry("steam", "20", "Balatro", vec![], "fixture");
        g2.steam_play_history = Some(raesir_backend::model::SteamPlayHistory {
            minutes_played: Some(180),
            last_played: Some(now.saturating_sub(86_400)),
        });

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
            catalog: vec![g1, g2],
            scanned_at: now,
        };
        let backend = fixture(dir.path());
        *backend.report.write().unwrap() = Some(Arc::new(report));

        let today = raesir_backend::game_sessions::today_utc();
        let year = raesir_backend::game_sessions::date_year(today);
        let all = backend.period_stats(
            raesir_backend::game_sessions::StatsPeriod::AllTime,
            today,
            &HashMap::new(),
        );
        assert_eq!(all.total_seconds, 18_000);
        assert_eq!(all.unique_games, 2);
        assert_eq!(all.top_games[0].title, "Balatro");
        assert_eq!(all.top_games[1].total_seconds, 7_200);
        assert_eq!(
            all.longest_session.as_ref().map(|s| s.duration_seconds),
            Some(1800)
        );

        let review = backend.year_in_review(year, &HashMap::new());
        assert_eq!(review.total_seconds, 1_800);
        assert_eq!(review.unique_games, 1);
    }

    #[test]
    fn per_game_overrides_and_hltb_choices_persist_and_restore_store_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = fixture(dir.path());
        let mut game = raesir_backend::catalog::entry("epic", "ctrl", "Control", vec![], "epic");
        game.cover = Some("https://cdn.example/store-cover.jpg".into());
        let fixture_path = dir.path().join("library.json");
        std::fs::write(
            &fixture_path,
            serde_json::to_vec(&serde_json::json!({
                "host_os": "linux",
                "games": [],
                "libraries": [],
                "volumes": [],
                "warnings": [],
                "owned_account": null,
                "catalog": [game],
            }))
            .unwrap(),
        )
        .unwrap();
        backend.fixture = Some(fixture_path);

        let initial = backend.cached().unwrap().unwrap();
        assert_eq!(initial.catalog[0].title, "Control");
        assert_eq!(
            initial.catalog[0].cover.as_deref(),
            Some("https://cdn.example/store-cover.jpg")
        );

        let custom_cover = dir.path().join("custom.png");
        image_codec::RgbaImage::from_pixel(16, 24, image_codec::Rgba([20, 40, 60, 255]))
            .save(&custom_cover)
            .unwrap();
        let (ov, report) = backend.import_local_cover("epic:ctrl", &custom_cover).unwrap();
        let managed = ov.cover_path.clone().unwrap();
        let report = report.unwrap();
        assert_eq!(report.catalog[0].cover.as_deref(), Some(managed.as_str()));

        let (_, report) = backend
            .update_game_override("epic:ctrl", |entry| {
                entry.title = Some("Control Ultimate".into());
                entry.steam_app_id = Some(870780);
            })
            .unwrap();
        let report = report.unwrap();
        assert_eq!(report.catalog[0].title, "Control Ultimate");
        assert_eq!(report.catalog[0].metadata_steam_appid, Some(870780));
        assert_eq!(
            backend.original_game("epic:ctrl").unwrap().title,
            "Control"
        );

        // HLTB manual selection persists and reads from offline cache.
        let hit = raesir_backend::hltb::SearchHit {
            game_id: 57507,
            game_name: "Control".into(),
            comp_main: Some(43_200.0),
            comp_plus: Some(72_000.0),
            comp_100: Some(108_000.0),
            ..Default::default()
        };
        let (entry, _) = backend
            .set_hltb_match(&report.catalog[0], Some(&hit))
            .unwrap();
        assert_eq!(entry.as_ref().unwrap().game_id, 57507);
        assert_eq!(
            backend
                .cached_hltb(&report.catalog[0])
                .unwrap()
                .unwrap()
                .compact_label()
                .as_deref(),
            Some("Main 12h · Extra 20h")
        );

        // Resetting cover and metadata restores original store title & cover URL.
        let (_, report) = backend.reset_game_cover("epic:ctrl").unwrap();
        assert_eq!(
            report.unwrap().catalog[0].cover.as_deref(),
            Some("https://cdn.example/store-cover.jpg")
        );
        let (_, report) = backend
            .update_game_override("epic:ctrl", |entry| {
                entry.title = None;
                entry.steam_app_id = None;
            })
            .unwrap();
        let report = report.unwrap();
        assert_eq!(report.catalog[0].title, "Control");
        assert!(report.catalog[0].metadata_steam_appid.is_none());

        backend.clear_hltb_match("epic:ctrl").unwrap();
        assert!(backend.cached_hltb(&report.catalog[0]).is_none());
    }

    #[test]
    fn proton_mangohud_tuning_and_diagnostic_fixes_integrate_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());

        backend.set_proton_auto_update_latest(false).unwrap();
        backend
            .set_default_proton(Some("GE-Proton-latest".into()))
            .unwrap();
        let reopened = fixture(dir.path());
        assert!(!reopened.proton_config().auto_update_latest);
        assert_eq!(
            reopened.proton_config().default_proton.as_deref(),
            Some("GE-Proton-latest")
        );

        let mut mh = backend.mangohud_config();
        mh.enabled = true;
        mh.fps_limit = Some(120);
        backend.set_mangohud_config(mh).unwrap();
        let reopened = fixture(dir.path());
        assert!(reopened.mangohud_config().enabled);
        assert_eq!(reopened.mangohud_config().fps_limit, Some(120));
        assert!(backend.data.join("mangohud/global.conf").is_file());

        let mut tuning = backend.game_tuning("steam:42");
        tuning.sandbox.enabled = true;
        tuning.reshade.enabled = true;
        backend.set_game_tuning("steam:42", tuning).unwrap();

        let report = raesir_backend::diagnostics::DiagnosticReport {
            game_key: "steam:42".into(),
            game_title: "Test".into(),
            exit_code: Some(1),
            elapsed_ms: 800,
            log_path: None,
            log_excerpt: String::new(),
            findings: vec![],
        };
        backend
            .apply_diagnostic_fix(
                &report,
                &raesir_backend::diagnostics::DiagnosticFix::DisableSandbox,
            )
            .unwrap();
        backend
            .apply_diagnostic_fix(
                &report,
                &raesir_backend::diagnostics::DiagnosticFix::DisableReShade,
            )
            .unwrap();
        backend
            .apply_diagnostic_fix(
                &report,
                &raesir_backend::diagnostics::DiagnosticFix::DisableEsync,
            )
            .unwrap();

        let updated = backend.game_tuning("steam:42");
        assert!(!updated.sandbox.enabled);
        assert!(!updated.reshade.enabled);
        assert_eq!(
            updated.env_vars.get("PROTON_NO_ESYNC").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn replay_overlay_configs_and_local_captures_integrate_with_details() {
        use raesir_backend::{
            overlay::config::OverlayEdge,
            replay::{
                config::{GameReplayOverride, ReplayCodec, ReplayStorage},
                library::{CaptureKind, GameCapture, register_capture},
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());

        let mut replay_cfg = backend.replay_config();
        replay_cfg.enabled = true;
        replay_cfg.set_game_override(
            "steam:440".into(),
            GameReplayOverride {
                enabled: Some(true),
                codec: Some(ReplayCodec::Lossless),
                storage: Some(ReplayStorage::Disk),
                ..Default::default()
            },
        );
        backend.set_replay_config(replay_cfg).unwrap();

        let mut overlay_cfg = backend.overlay_config();
        overlay_cfg.enabled = true;
        overlay_cfg.edge = OverlayEdge::Left;
        backend.set_overlay_config(overlay_cfg).unwrap();

        let reopened = fixture(dir.path());
        let resolved = reopened.replay_config().resolve_for_game("steam:440");
        assert!(resolved.enabled);
        assert!(resolved.options.is_lossless());
        assert_eq!(resolved.options.storage, ReplayStorage::Disk);
        assert!(reopened.overlay_config().enabled);
        assert_eq!(reopened.overlay_config().edge, OverlayEdge::Left);

        let clip = dir.path().join("clip.mkv");
        std::fs::write(&clip, b"mkv").unwrap();
        register_capture(
            &reopened.data,
            GameCapture {
                id: "c1".into(),
                game_key: "steam:440".into(),
                game_title: "TF2".into(),
                kind: CaptureKind::Replay,
                path: clip.clone(),
                thumbnail: None,
                created_at: 42,
                duration_secs: Some(30),
                codec: Some(ReplayCodec::Lossless),
                lossless: true,
            },
        )
        .unwrap();

        let mut details = raesir_backend::details::Details::default();
        reopened.attach_local_captures("steam:440", &mut details);
        assert_eq!(details.media.len(), 1);
        assert!(details.media[0].video);
        assert_eq!(details.media[0].url, clip.to_string_lossy());
        assert_eq!(
            reopened.detail_media(&clip.to_string_lossy()).unwrap(),
            clip.to_string_lossy()
        );
    }

    #[test]
    fn sideload_and_multiple_nintendo_consoles_group_cleanly_in_visible_stores() {
        use raesir_backend::{
            emulation::LaunchKind,
            sideload::{RomFolder, SideloadGame},
        };
        let dir = tempfile::tempdir().unwrap();
        let backend = fixture(dir.path());
        let sideload_idx = crate::STORES.iter().position(|s| *s == "sideload").unwrap();
        let emulated_idx = crate::STORES.iter().position(|s| *s == "emulated").unwrap();
        assert!(!backend.visible_stores().contains(&sideload_idx));
        assert!(!backend.visible_stores().contains(&emulated_idx));

        let script = dir.path().join("game.sh");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        let report = backend
            .save_sideload_game(SideloadGame {
                id: String::new(),
                title: "Sideloaded Indie".into(),
                target: script.to_string_lossy().into_owned(),
                args: String::new(),
                working_dir: None,
                cover: None,
                os: Os::host(),
            })
            .unwrap();
        assert_eq!(report.catalog.len(), 1);
        assert!(backend.visible_stores().contains(&sideload_idx));

        let emu = dir.path().join("emu");
        std::fs::write(&emu, b"emu").unwrap();
        let switch_dir = dir.path().join("switch");
        let gba_dir = dir.path().join("gba");
        std::fs::create_dir_all(&switch_dir).unwrap();
        std::fs::create_dir_all(&gba_dir).unwrap();
        std::fs::write(switch_dir.join("Zelda (USA).nsp"), b"x").unwrap();
        std::fs::write(gba_dir.join("Metroid Fusion (USA).gba"), b"x").unwrap();

        let (_, switch_count) = backend
            .save_rom_folder(RomFolder {
                id: String::new(),
                name: String::new(),
                emulator_id: "eden".into(),
                profile_id: "switch".into(),
                emulator_name: "Eden".into(),
                platform_name: "Nintendo Switch".into(),
                launch_kind: LaunchKind::Native,
                executable: emu.to_string_lossy().into_owned(),
                flatpak_id: None,
                args_template: "-f -g {ImagePath}".into(),
                directory: switch_dir.to_string_lossy().into_owned(),
                extensions: vec!["nsp".into()],
                rom_glob: None,
                scan_subfolders: true,
                os: Os::host(),
            })
            .unwrap();
        assert_eq!(switch_count, 1);

        let (report, gba_count) = backend
            .save_rom_folder(RomFolder {
                id: String::new(),
                name: String::new(),
                emulator_id: "mgba".into(),
                profile_id: "gba".into(),
                emulator_name: "mGBA".into(),
                platform_name: "Game Boy Advance".into(),
                launch_kind: LaunchKind::Native,
                executable: emu.to_string_lossy().into_owned(),
                flatpak_id: None,
                args_template: "{ImagePath}".into(),
                directory: gba_dir.to_string_lossy().into_owned(),
                extensions: vec!["gba".into()],
                rom_glob: None,
                scan_subfolders: true,
                os: Os::host(),
            })
            .unwrap();
        assert_eq!(gba_count, 1);
        assert!(backend.visible_stores().contains(&emulated_idx));
        let emulated_games: Vec<_> = report
            .catalog
            .iter()
            .filter(|g| g.store == "emulated")
            .collect();
        assert_eq!(emulated_games.len(), 2);

        let key = emulated_games[0].key.clone();
        let after = backend.remove_sideload_or_emulated(&key).unwrap();
        assert_eq!(
            after.catalog.iter().filter(|g| g.store == "emulated").count(),
            1
        );
    }
}
