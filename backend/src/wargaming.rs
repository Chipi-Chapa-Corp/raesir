use crate::{
    actions, downloads, http,
    model::*,
    steam,
    steam_control::{Operation, Phase, Progress},
};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const CHECK_INTERVAL: Duration = Duration::from_secs(15 * 60);
const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(8);
const PRELAUNCH_TIMEOUT: Duration = Duration::from_secs(4);
const START_GRACE: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartVersion {
    pub installed: String,
    pub available: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallState {
    pub app_id: String,
    pub installed: bool,
    pub version_name: String,
    pub client_type: Option<String>,
    pub lang: Option<String>,
    pub chain_id: Option<String>,
    pub metadata_version: Option<String>,
    pub metadata_protocol_version: Option<String>,
    pub update_urls: Vec<String>,
    pub parts: BTreeMap<String, PartVersion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub initial_version: String,
    pub target_version: String,
    pub download_bytes: u64,
    pub initial_parts: BTreeMap<String, String>,
    pub target_parts: BTreeMap<String, String>,
}

impl InstallState {
    pub fn local_pending_update(&self) -> Option<UpdateInfo> {
        let mut initial_parts = BTreeMap::new();
        let mut target_parts = BTreeMap::new();
        for (name, part) in &self.parts {
            if !part.available.is_empty() && part.installed != part.available {
                initial_parts.insert(name.clone(), part.installed.clone());
                target_parts.insert(name.clone(), part.available.clone());
            }
        }
        if target_parts.is_empty() {
            return None;
        }
        Some(UpdateInfo {
            initial_version: self.version_name.clone(),
            target_version: String::new(),
            download_bytes: 0,
            initial_parts,
            target_parts,
        })
    }

    pub fn has_part_mismatch(&self) -> bool {
        self.parts
            .values()
            .any(|part| !part.available.is_empty() && part.installed != part.available)
    }

    pub fn satisfies(&self, update: &UpdateInfo) -> bool {
        if !self.installed || self.has_part_mismatch() {
            return false;
        }
        if !update.target_parts.is_empty() {
            return update.target_parts.iter().all(|(name, target)| {
                let Some(part) = self.parts.get(name) else {
                    return false;
                };
                if !target.is_empty() && part.installed == *target {
                    return true;
                }
                update
                    .initial_parts
                    .get(name)
                    .is_some_and(|initial| part.installed != *initial)
            });
        }
        !update.target_version.is_empty() && self.version_name == update.target_version
            || (!update.initial_version.is_empty() && self.version_name != update.initial_version)
    }

    fn completed_parts(&self, update: &UpdateInfo) -> (usize, usize) {
        let total = update.target_parts.len();
        if total == 0 {
            return (0, 0);
        }
        let done = update
            .target_parts
            .iter()
            .filter(|(name, target)| {
                let Some(part) = self.parts.get(*name) else {
                    return false;
                };
                let settled = part.available.is_empty() || part.installed == part.available;
                settled
                    && ((!target.is_empty() && part.installed == **target)
                        || update
                            .initial_parts
                            .get(*name)
                            .is_some_and(|initial| part.installed != *initial))
            })
            .count();
        (done, total)
    }
}

struct WargamingJob {
    install_dir: PathBuf,
    update: UpdateInfo,
    phase: Phase,
    percent: Option<u8>,
    done_parts: usize,
    total_parts: usize,
    started_at: Option<Instant>,
}

impl WargamingJob {
    fn new(install_dir: PathBuf, update: UpdateInfo, phase: Phase) -> Self {
        let total_parts = update.target_parts.len();
        Self {
            install_dir,
            update,
            phase,
            percent: None,
            done_parts: 0,
            total_parts,
            started_at: (phase == Phase::Starting).then(Instant::now),
        }
    }

    fn progress(&self) -> Progress {
        let detail = match self.phase {
            Phase::Available => {
                let version = if self.update.target_version.is_empty() {
                    "Update available".to_owned()
                } else {
                    format!("Update {}", self.update.target_version)
                };
                Some(if self.update.download_bytes > 0 {
                    format!(
                        "{version} · {}",
                        downloads::format_bytes(self.update.download_bytes)
                    )
                } else {
                    version
                })
            }
            Phase::Starting => Some("Opening Wargaming Game Center…".into()),
            Phase::Downloading | Phase::Installing => {
                if self.total_parts > 0 && self.done_parts > 0 {
                    Some(format!(
                        "Updating in Wargaming Game Center ({}/{})",
                        self.done_parts, self.total_parts
                    ))
                } else {
                    Some("Updating in Wargaming Game Center…".into())
                }
            }
            Phase::Complete => None,
            _ => None,
        };
        Progress {
            operation: Operation::Update,
            phase: self.phase,
            percent: match self.phase {
                Phase::Complete => Some(100),
                Phase::Downloading | Phase::Installing => self.percent,
                _ => None,
            },
            error: None,
            controllable: self.phase == Phase::Available,
            detail,
            downloaded_bytes: None,
            scheduled_at: None,
        }
    }

    fn observe(&mut self, state: &InstallState, has_update_data: bool) {
        if state.satisfies(&self.update) {
            self.phase = Phase::Complete;
            self.percent = Some(100);
            self.done_parts = self.total_parts;
            return;
        }
        if !matches!(
            self.phase,
            Phase::Starting | Phase::Downloading | Phase::Installing
        ) {
            return;
        }
        let (done, total) = state.completed_parts(&self.update);
        self.done_parts = done;
        self.total_parts = total;
        let patching = state.has_part_mismatch() || has_update_data || done > 0;
        if patching {
            self.phase = if has_update_data || done > 0 {
                Phase::Installing
            } else {
                Phase::Downloading
            };
            self.percent =
                (done > 0 && total > 0).then(|| ((done * 100) / total).min(99) as u8);
            self.started_at = Some(Instant::now());
        } else if self.phase == Phase::Starting
            && self
                .started_at
                .is_some_and(|started| started.elapsed() >= START_GRACE)
        {
            self.phase = Phase::Available;
            self.percent = None;
            self.started_at = None;
        }
    }
}

#[derive(Default)]
pub struct UpdateManager {
    jobs: Mutex<HashMap<String, WargamingJob>>,
    last_check: Mutex<Option<Instant>>,
}

impl UpdateManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observing(&self) -> bool {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|job| {
                !matches!(
                    job.phase,
                    Phase::Available | Phase::Complete | Phase::Failed
                )
            })
    }

    pub fn snapshot(&self) -> HashMap<String, Progress> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(key, job)| (key.clone(), job.progress()))
            .collect()
    }

    pub fn finish(&self) {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, job| job.phase != Phase::Complete);
    }

    pub fn refresh(&self) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.is_empty() {
            return;
        }
        let mut finished_outside = Vec::new();
        for (key, job) in jobs.iter_mut() {
            let Ok(state) = read_install_state(&job.install_dir) else {
                continue;
            };
            let was_available = job.phase == Phase::Available;
            let has_update_data = job.install_dir.join("update_data").is_dir();
            job.observe(&state, has_update_data);
            if was_available && job.phase == Phase::Complete {
                finished_outside.push(key.clone());
            }
        }
        for key in finished_outside {
            jobs.remove(&key);
        }
    }

    pub fn check_updates(&self, report: &Report, force: bool) -> Vec<String> {
        {
            let mut last = self.last_check.lock().unwrap_or_else(|e| e.into_inner());
            if !force && last.is_some_and(|t| t.elapsed() < CHECK_INTERVAL) {
                return vec![];
            }
            *last = Some(Instant::now());
        }
        let mut errors = Vec::new();
        for game in report
            .catalog
            .iter()
            .filter(|game| game.store == "wargaming" && game.library.is_some())
        {
            let Some(install_dir) = local_install_dir(game) else {
                continue;
            };
            match check_install_update(&install_dir, BACKGROUND_TIMEOUT) {
                Ok(Some(update)) => self.record_available(&game.key, install_dir, update),
                Ok(None) => self.record_up_to_date(&game.key),
                Err(error) => errors.push(format!("Wargaming update check ({}): {error}", game.title)),
            }
        }
        errors
    }

    pub fn start_update(&self, report: &Report, key: &str) -> Result<bool, String> {
        let has_job = self
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(key);
        if !has_job {
            return Ok(false);
        }
        let game = report
            .catalog
            .iter()
            .find(|g| g.key == key)
            .ok_or("Game is no longer in the library")?;
        let action = update_action(game).ok_or("Wargaming Game Center is unavailable")?;
        actions::dispatch(&action.target)?;
        if let Some(job) = self
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(key)
        {
            job.phase = Phase::Starting;
            job.percent = None;
            job.started_at = Some(Instant::now());
        }
        Ok(true)
    }

    pub fn prelaunch_redirect(
        &self,
        report: &Report,
        game: &LibraryGame,
    ) -> Result<Option<String>, String> {
        if !bypasses_wgc(game) {
            return Ok(None);
        }
        let Some(install_dir) = local_install_dir(game) else {
            return Ok(None);
        };
        if let Ok(state) = read_install_state(&install_dir) {
            let existing = {
                let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(job) = jobs.get_mut(&game.key) {
                    if state.satisfies(&job.update) {
                        jobs.remove(&game.key);
                        None
                    } else {
                        Some(job.update.clone())
                    }
                } else {
                    None
                }
            };
            if let Some(update) = existing {
                self.start_update(report, &game.key)?;
                return Ok(Some(redirect_notice(&update)));
            }
        }
        let update = match check_install_update(&install_dir, PRELAUNCH_TIMEOUT) {
            Ok(Some(update)) => update,
            Ok(None) => return Ok(None),
            Err(_) => {
                let Ok(state) = read_install_state(&install_dir) else {
                    return Ok(None);
                };
                match state.local_pending_update() {
                    Some(update) => update,
                    None => return Ok(None),
                }
            }
        };
        self.record_available(&game.key, install_dir, update.clone());
        self.start_update(report, &game.key)?;
        Ok(Some(redirect_notice(&update)))
    }

    fn record_available(&self, key: &str, install_dir: PathBuf, update: UpdateInfo) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = jobs.get_mut(key)
            && !matches!(
                existing.phase,
                Phase::Available | Phase::Complete | Phase::Failed
            )
        {
            existing.install_dir = install_dir;
            existing.update = update;
            existing.total_parts = existing.update.target_parts.len();
            return;
        }
        jobs.insert(
            key.to_owned(),
            WargamingJob::new(install_dir, update, Phase::Available),
        );
    }

    fn record_up_to_date(&self, key: &str) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = jobs.get_mut(key) {
            if matches!(
                existing.phase,
                Phase::Starting | Phase::Downloading | Phase::Installing
            ) {
                existing.phase = Phase::Complete;
                existing.percent = Some(100);
            } else {
                jobs.remove(key);
            }
        }
    }
}

fn redirect_notice(update: &UpdateInfo) -> String {
    if update.target_version.is_empty() {
        "Update available — opened Wargaming Game Center.".into()
    } else {
        format!(
            "Update {} available — opened Wargaming Game Center.",
            update.target_version
        )
    }
}

pub fn bypasses_wgc(game: &LibraryGame) -> bool {
    game.store == "wargaming"
        && game.library.is_some()
        && game.launch.as_ref().map(|a| &a.target) != game.library.as_ref().map(|a| &a.target)
}

fn local_install_dir(game: &LibraryGame) -> Option<PathBuf> {
    game.installations
        .iter()
        .find(|i| i.os == Os::host() && matches!(i.state.as_str(), "installed" | "external"))
        .map(|i| PathBuf::from(&i.path))
        .filter(|path| path.join("game_info.xml").is_file())
}

pub fn update_action(game: &LibraryGame) -> Option<GameAction> {
    let mut action = game.library.clone()?;
    if let ActionTarget::Command { program, args, .. } = &mut action.target {
        let is_helper = |value: &str| {
            value
                .replace('\\', "/")
                .rsplit('/')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case("wgc_api.exe"))
        };
        let invokes_helper = is_helper(program) || args.iter().any(|arg| is_helper(arg));
        if invokes_helper {
            for arg in args.iter_mut() {
                if arg == "--open" {
                    *arg = "--update".into();
                }
            }
        }
    }
    Some(action)
}

pub fn read_install_state(install_dir: &Path) -> Result<InstallState, String> {
    let info_text = steam::read_text(&install_dir.join("game_info.xml"))?;
    let info = parse_xml(&info_text)?;
    let game = info
        .root_element()
        .children()
        .find(|n| n.has_tag_name("game"))
        .ok_or("Wargaming game state is missing")?;
    let app_id = child_text(game, "id")
        .ok_or("Wargaming application ID is missing")?
        .to_ascii_uppercase();
    let installed =
        child_text(game, "installed").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let version_name = child_text(game, "version_name")
        .unwrap_or_default()
        .to_owned();
    let client_type = child_text(game, "client_type").map(str::to_owned);
    let lang = child_text(game, "localization").map(str::to_owned);
    let update_urls = game
        .children()
        .find(|n| n.has_tag_name("update_urls"))
        .into_iter()
        .flat_map(|node| node.children())
        .filter(|n| n.has_tag_name("value"))
        .filter_map(|n| n.text().map(str::trim))
        .filter(|url| url.starts_with("https://"))
        .map(str::to_owned)
        .collect();
    let mut parts = BTreeMap::new();
    if let Some(part_versions) = game.children().find(|n| n.has_tag_name("part_versions")) {
        for node in part_versions
            .children()
            .filter(|n| n.has_tag_name("version"))
        {
            if let (Some(name), Some(installed_ver)) = (
                node.attribute("name").map(str::trim).filter(|s| !s.is_empty()),
                node.attribute("installed")
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                let available = node
                    .attribute("available")
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_owned();
                parts.insert(
                    name.to_owned(),
                    PartVersion {
                        installed: installed_ver.to_owned(),
                        available,
                    },
                );
            }
        }
    }
    let metadata = steam::read_text(&install_dir.join("game_metadata/metadata.xml"))
        .and_then(|text| parse_metadata_fields(&text))
        .unwrap_or_default();
    Ok(InstallState {
        app_id,
        installed,
        version_name,
        client_type,
        lang,
        chain_id: metadata.chain_id,
        metadata_version: metadata.version,
        metadata_protocol_version: metadata.protocol_version,
        update_urls,
        parts,
    })
}

#[derive(Default)]
struct MetadataFields {
    chain_id: Option<String>,
    version: Option<String>,
    protocol_version: Option<String>,
}

fn parse_metadata_fields(text: &str) -> Result<MetadataFields, String> {
    let doc = parse_xml(text)?;
    let root = doc.root_element();
    let protocol_version = root
        .attribute("version")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let version = child_text(root, "version").map(str::to_owned);
    let section = root
        .children()
        .find(|n| n.has_tag_name("predefined_section"))
        .unwrap_or(root);
    let chain_id = child_text(section, "chain_id").map(str::to_owned);
    Ok(MetadataFields {
        chain_id,
        version,
        protocol_version,
    })
}

pub fn build_patches_chain_query(state: &InstallState) -> Vec<(String, String)> {
    let mut params = vec![
        ("game_id".into(), state.app_id.clone()),
        ("protocol_version".into(), "1.11".into()),
    ];
    if let Some(version) = &state.metadata_version {
        params.push(("metadata_version".into(), version.clone()));
    }
    if let Some(proto) = &state.metadata_protocol_version {
        params.push(("metadata_protocol_version".into(), proto.clone()));
    }
    if let Some(client_type) = &state.client_type {
        params.push(("client_type".into(), client_type.clone()));
    }
    if let Some(lang) = &state.lang {
        params.push(("lang".into(), lang.clone()));
    }
    if let Some(chain_id) = &state.chain_id {
        params.push(("chain_id".into(), chain_id.clone()));
    }
    params.push(("game_installation".into(), "false".into()));
    params.push(("gc_publisher".into(), "wargaming".into()));
    for (name, part) in &state.parts {
        params.push((format!("{name}_current_version"), part.installed.clone()));
    }
    params
}

pub fn parse_patches_chain(xml: &str, state: &InstallState) -> Result<Option<UpdateInfo>, String> {
    let doc = parse_xml(xml)?;
    let root = doc.root_element();
    if !root.has_tag_name("protocol") || root.attribute("name") != Some("patches_chain") {
        return Err("Unexpected Wargaming update response".into());
    }
    let mut target_parts = BTreeMap::new();
    let mut download_bytes = 0_u64;
    let mut patch_count = 0_usize;
    for chain in root
        .children()
        .filter(|n| n.has_tag_name("patches_chain"))
        .filter(|n| n.attribute("type").is_none_or(|t| t == "install"))
    {
        for patch in chain.children().filter(|n| n.has_tag_name("patch")) {
            patch_count += 1;
            if let (Some(part), Some(version_to)) =
                (child_text(patch, "part"), child_text(patch, "version_to"))
            {
                target_parts.insert(part.to_owned(), version_to.to_owned());
            }
            if let Some(files) = patch.children().find(|n| n.has_tag_name("files")) {
                for file in files.children().filter(|n| n.has_tag_name("file")) {
                    if let Some(size) = child_text(file, "size").and_then(|s| s.parse::<u64>().ok())
                    {
                        download_bytes = download_bytes.saturating_add(size);
                    }
                }
            }
        }
    }
    if patch_count == 0 {
        return Ok(None);
    }
    let target_version = child_text(root, "version_name")
        .unwrap_or_default()
        .to_owned();
    let initial_parts = target_parts
        .keys()
        .filter_map(|name| {
            state
                .parts
                .get(name)
                .map(|part| (name.clone(), part.installed.clone()))
        })
        .collect();
    Ok(Some(UpdateInfo {
        initial_version: state.version_name.clone(),
        target_version,
        download_bytes,
        initial_parts,
        target_parts,
    }))
}

pub fn check_install_update(
    install_dir: &Path,
    timeout: Duration,
) -> Result<Option<UpdateInfo>, String> {
    let state = read_install_state(install_dir)?;
    if !state.installed || state.parts.is_empty() {
        return Ok(None);
    }
    if http::network_disabled() || state.update_urls.is_empty() {
        return Ok(state.local_pending_update());
    }
    let params = build_patches_chain_query(&state);
    let client = http::https_only()?;
    let mut last_error = None;
    for base in &state.update_urls {
        let url = format!("{}/api/v1/patches_chain/", base.trim_end_matches('/'));
        match client
            .get(&url)
            .query(&params)
            .timeout(timeout)
            .send()
            .and_then(|resp| resp.error_for_status())
            .and_then(|resp| resp.text())
        {
            Ok(body) => return parse_patches_chain(&body, &state),
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    if let Some(local) = state.local_pending_update() {
        return Ok(Some(local));
    }
    Err(last_error.unwrap_or_else(|| "Wargaming update check failed".into()))
}

fn parse_xml(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|_| "Invalid Wargaming XML".into())
}

fn child_text<'a>(node: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.has_tag_name(name))?
        .text()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_game_files(
        dir: &Path,
        version_name: &str,
        parts: &[(&str, &str, &str)],
        update_urls: &[&str],
    ) {
        fs::create_dir_all(dir.join("game_metadata")).unwrap();
        let urls: String = update_urls
            .iter()
            .map(|u| format!("<value>{u}</value>"))
            .collect();
        let part_xml: String = parts
            .iter()
            .map(|(name, installed, available)| {
                format!(
                    "<version name=\"{name}\" installed=\"{installed}\" available=\"{available}\"/>"
                )
            })
            .collect();
        fs::write(
            dir.join("game_info.xml"),
            format!(
                "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
                <protocol name=\"game_info\" version=\"2.16\" wgc_publisher_id=\"wargaming\">
                  <game>
                    <id>WOT.EU.PRODUCTION</id>
                    <installed>true</installed>
                    <localization>EN</localization>
                    <client_type>hd</client_type>
                    <version_name>{version_name}</version_name>
                    <update_urls>{urls}</update_urls>
                    <part_versions>{part_xml}</part_versions>
                  </game>
                </protocol>"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("game_metadata/metadata.xml"),
            "<protocol name=\"app_metadata\" version=\"7.2\" wgc_publisher_id=\"wargaming,steam\">
                <version>20261205151442</version>
                <predefined_section>
                    <app_id>WOT.EU.PRODUCTION</app_id>
                    <chain_id>sd3_hd3</chain_id>
                </predefined_section>
            </protocol>",
        )
        .unwrap();
    }

    fn sample_game(install_dir: &Path, launch: GameAction, library: GameAction) -> LibraryGame {
        let mut game = crate::catalog::entry(
            "wargaming",
            "WOT.EU.PRODUCTION",
            "World of Tanks",
            vec![crate::catalog::install(
                "wgc",
                install_dir.to_string_lossy().into_owned(),
                Os::host(),
                true,
            )],
            "wgc",
        );
        game.client = "Wargaming Game Center".into();
        game.launch = Some(launch);
        game.library = Some(library);
        game
    }

    #[test]
    fn reads_install_state_and_builds_patches_chain_query() {
        let dir = tempfile::tempdir().unwrap();
        write_game_files(
            dir.path(),
            "2.4.2.5544",
            &[
                ("client", "2.4.2.24147", "2.4.2.24147"),
                ("locale", "2.4.2.2672758", "2.4.2.2672758"),
            ],
            &[
                "http://insecure.example.com/",
                "https://wgus-woteu.wargaming.net/",
            ],
        );
        let state = read_install_state(dir.path()).unwrap();
        assert_eq!(state.app_id, "WOT.EU.PRODUCTION");
        assert!(state.installed);
        assert_eq!(state.version_name, "2.4.2.5544");
        assert_eq!(state.client_type.as_deref(), Some("hd"));
        assert_eq!(state.lang.as_deref(), Some("EN"));
        assert_eq!(state.chain_id.as_deref(), Some("sd3_hd3"));
        assert_eq!(state.metadata_version.as_deref(), Some("20261205151442"));
        assert_eq!(state.metadata_protocol_version.as_deref(), Some("7.2"));
        assert_eq!(state.update_urls, vec!["https://wgus-woteu.wargaming.net/"]);

        let params: BTreeMap<_, _> = build_patches_chain_query(&state).into_iter().collect();
        assert_eq!(params["game_id"], "WOT.EU.PRODUCTION");
        assert_eq!(params["protocol_version"], "1.11");
        assert_eq!(params["chain_id"], "sd3_hd3");
        assert_eq!(params["client_current_version"], "2.4.2.24147");
        assert_eq!(params["locale_current_version"], "2.4.2.2672758");
    }

    #[test]
    fn parses_install_patches_and_ignores_preload_chains() {
        let dir = tempfile::tempdir().unwrap();
        write_game_files(
            dir.path(),
            "2.4.2.5544",
            &[
                ("client", "2.4.2.24147", "2.4.2.24147"),
                ("locale", "2.4.2.2672758", "2.4.2.2672758"),
            ],
            &["https://wgus-woteu.wargaming.net/"],
        );
        let state = read_install_state(dir.path()).unwrap();

        let install_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <protocol name="patches_chain" version="1.11">
          <patches_chain type="install">
            <patch>
              <files><file><size>42866214</size></file></files>
              <part>locale</part>
              <version_from>0</version_from>
              <version_to>2.4.2.2682432</version_to>
            </patch>
            <patch>
              <files><file><size>100000000</size></file></files>
              <part>client</part>
              <version_from>2.4.2.24147</version_from>
              <version_to>2.4.2.24160</version_to>
            </patch>
            <patch>
              <files><file><size>95723199</size></file></files>
              <part>client</part>
              <version_from>2.4.2.24160</version_from>
              <version_to>2.4.2.24168</version_to>
            </patch>
          </patches_chain>
          <patches_chain type="preload">
            <patch>
              <files><file><size>999999999</size></file></files>
              <part>client</part>
              <version_to>2.5.0.0</version_to>
            </patch>
          </patches_chain>
          <version_name>2.4.2.5556</version_name>
        </protocol>"#;
        let update = parse_patches_chain(install_xml, &state).unwrap().unwrap();
        assert_eq!(update.target_version, "2.4.2.5556");
        assert_eq!(update.download_bytes, 42_866_214 + 100_000_000 + 95_723_199);
        assert_eq!(update.target_parts["client"], "2.4.2.24168");
        assert_eq!(update.target_parts["locale"], "2.4.2.2682432");
        assert_eq!(update.initial_parts["client"], "2.4.2.24147");

        let preload_only_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <protocol name="patches_chain" version="1.11">
          <patches_chain type="preload">
            <patch>
              <files><file><size>50000000</size></file></files>
              <part>client</part>
              <version_to>2.5.0.0</version_to>
            </patch>
          </patches_chain>
          <version_name>2.4.2.5544</version_name>
        </protocol>"#;
        assert!(parse_patches_chain(preload_only_xml, &state).unwrap().is_none());

        let up_to_date_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <protocol name="patches_chain" version="1.11">
          <meta_need_update>False</meta_need_update>
          <version_name>2.4.2.5556</version_name>
        </protocol>"#;
        assert!(parse_patches_chain(up_to_date_xml, &state).unwrap().is_none());
    }

    #[test]
    fn tracks_mid_update_progress_completion_and_external_finish() {
        let dir = tempfile::tempdir().unwrap();
        write_game_files(
            dir.path(),
            "2.4.2.5544",
            &[
                ("client", "2.4.2.24147", "2.4.2.24147"),
                ("hdcontent", "2.4.2.24147", "2.4.2.24147"),
                ("locale", "2.4.2.2672758", "2.4.2.2672758"),
                ("sdcontent", "2.4.2.24147", "2.4.2.24147"),
            ],
            &[],
        );
        let update = UpdateInfo {
            initial_version: "2.4.2.5544".into(),
            target_version: "2.4.2.5556".into(),
            download_bytes: 256_100_000,
            initial_parts: BTreeMap::from([
                ("client".into(), "2.4.2.24147".into()),
                ("hdcontent".into(), "2.4.2.24147".into()),
                ("locale".into(), "2.4.2.2672758".into()),
                ("sdcontent".into(), "2.4.2.24147".into()),
            ]),
            target_parts: BTreeMap::from([
                ("client".into(), "2.4.2.24168".into()),
                ("hdcontent".into(), "2.4.2.24168".into()),
                ("locale".into(), "2.4.2.2682432".into()),
                ("sdcontent".into(), "2.4.2.24168".into()),
            ]),
        };

        let mut job = WargamingJob::new(dir.path().to_path_buf(), update.clone(), Phase::Available);
        let available = job.progress();
        assert_eq!(available.phase, Phase::Available);
        assert!(available.controllable);
        assert!(available.blocks_play());
        assert_eq!(available.detail.as_deref(), Some("Update 2.4.2.5556 · 256.1 Mb"));

        job.phase = Phase::Starting;
        job.started_at = Some(Instant::now());
        write_game_files(
            dir.path(),
            "2.4.2.5544",
            &[
                ("client", "2.4.2.24147", "2.4.2.24168"),
                ("hdcontent", "2.4.2.24147", "2.4.2.24168"),
                ("locale", "2.4.2.2682432", "2.4.2.2682432"),
                ("sdcontent", "2.4.2.24147", "2.4.2.24168"),
            ],
            &[],
        );
        let mid_state = read_install_state(dir.path()).unwrap();
        assert!(mid_state.local_pending_update().is_some());
        assert!(!mid_state.satisfies(&update));
        job.observe(&mid_state, true);
        let mid_progress = job.progress();
        assert_eq!(mid_progress.phase, Phase::Installing);
        assert_eq!(mid_progress.percent, Some(25));
        assert!(!mid_progress.controllable);
        assert_eq!(
            mid_progress.detail.as_deref(),
            Some("Updating in Wargaming Game Center (1/4)")
        );

        write_game_files(
            dir.path(),
            "2.4.2.5560",
            &[
                ("client", "2.4.2.24175", "2.4.2.24175"),
                ("hdcontent", "2.4.2.24175", "2.4.2.24175"),
                ("locale", "2.4.2.2682499", "2.4.2.2682499"),
                ("sdcontent", "2.4.2.24175", "2.4.2.24175"),
            ],
            &[],
        );
        let newer_state = read_install_state(dir.path()).unwrap();
        assert!(newer_state.satisfies(&update));
        job.observe(&newer_state, false);
        assert_eq!(job.progress().phase, Phase::Complete);
        assert_eq!(job.progress().percent, Some(100));

        let manager = UpdateManager::new();
        manager.record_available("wargaming:WOT.EU.PRODUCTION", dir.path().to_path_buf(), update);
        assert!(manager.snapshot().contains_key("wargaming:WOT.EU.PRODUCTION"));
        manager.refresh();
        assert!(!manager.snapshot().contains_key("wargaming:WOT.EU.PRODUCTION"));
    }

    #[test]
    fn update_action_upgrades_wgc_api_open_to_update_and_preserves_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let direct_launch = crate::catalog::command(
            "Proton",
            "/usr/bin/proton".into(),
            vec!["run".into(), "WorldOfTanks.exe".into()],
        );
        let helper_library = crate::catalog::command(
            "Wargaming Game Center",
            "C:\\Games\\World_of_Tanks_EU\\wgc_api.exe".into(),
            vec!["--open".into()],
        );
        let game = sample_game(dir.path(), direct_launch.clone(), helper_library);
        assert!(bypasses_wgc(&game));
        let ActionTarget::Command { args, .. } = update_action(&game).unwrap().target else {
            panic!("expected command");
        };
        assert_eq!(args, vec!["--update"]);

        let steam_library = crate::catalog::url("Steam", "steam://rungameid/12345".into());
        let proton_game = sample_game(dir.path(), direct_launch, steam_library.clone());
        assert!(bypasses_wgc(&proton_game));
        assert_eq!(update_action(&proton_game).unwrap().target, steam_library.target);

        let wgc_launch_game = sample_game(dir.path(), steam_library.clone(), steam_library);
        assert!(!bypasses_wgc(&wgc_launch_game));
    }

    #[cfg(unix)]
    #[test]
    fn prelaunch_redirect_intercepts_pending_local_update_and_allows_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let direct_launch = crate::catalog::command(
            "Proton",
            "/bin/true".into(),
            vec!["WorldOfTanks.exe".into()],
        );
        let wgc_library = crate::catalog::command("Wargaming Game Center", "/bin/true".into(), vec![]);
        let game = sample_game(dir.path(), direct_launch, wgc_library);
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        report.catalog.push(game.clone());

        write_game_files(
            dir.path(),
            "2.4.2.5556",
            &[("client", "2.4.2.24168", "2.4.2.24168")],
            &[],
        );
        let manager = UpdateManager::new();
        assert_eq!(manager.prelaunch_redirect(&report, &game).unwrap(), None);
        assert!(!manager.observing());

        write_game_files(
            dir.path(),
            "2.4.2.5544",
            &[("client", "2.4.2.24147", "2.4.2.24168")],
            &[],
        );
        let notice = manager.prelaunch_redirect(&report, &game).unwrap();
        assert_eq!(
            notice.as_deref(),
            Some("Update available — opened Wargaming Game Center.")
        );
        assert!(manager.observing());
        assert_eq!(
            manager.snapshot()["wargaming:WOT.EU.PRODUCTION"].phase,
            Phase::Starting
        );
    }
}

