//! Mod catalogs and profiles, with Thunderstore and game-specific installers.
use crate::model::LibraryGame;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use thunderstore_engine::{
    client::ThunderstoreClient, ecosystem::Ecosystem, models::PackageIndex, profile::modlist,
};

mod activation;
mod archive;
mod deadlock;
mod dependencies;
mod details;
pub mod dll_overrides;
pub mod fomod;
mod gamebanana;
mod hexium;
mod install;
mod launch;
pub mod load_order;
mod modde;
mod modworkshop;
mod nexus;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod nexus_account;
mod nexus_details;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod nexus_install;
mod noita;
pub mod overlay;
pub mod plugins;
mod profiles;
mod providers;
pub mod recipes;
mod requirements;
mod sneakout;
mod stardew;
pub(crate) mod steam;
mod updates;
pub mod uri_handler;
mod workshop;
pub use dll_overrides::DetectedExtender;
pub use launch::LaunchTask;
pub use launch::direct::available as modded_launch_available;
pub use load_order::{ConflictReport, FileConflict, ModConflicts};
pub use modde::can_install as can_install_modde;
pub use modde::check_install as check_modde_install;
pub use nexus_details::thunderstore_package_from_url;
pub use nexus::has_managed_nexus;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use nexus_install::NexusInstall;
pub use overlay::{OverlaySupport, OverwriteSummary};
pub use plugins::{PluginEntry, is_bethesda_game};
pub use steam::helper as steam_helper;
pub use updates::{UpdateIssue, UpdateReport};
pub use uri_handler::{HandlerStatus, ModUri, NxmLink, Ror2mmLink};
pub use workshop::can_manage as can_manage_workshop;
pub use workshop::check_manage as check_workshop_management;

static ECOSYSTEM: LazyLock<Ecosystem> = LazyLock::new(|| {
    let mut ecosystem = Ecosystem::bundled();
    // The 0.3.0 snapshot has no routes for Lovely, silently recording regular
    // packages without copying any payload. Keep each Lua package's full tree.
    for game in ecosystem.games.values_mut() {
        for profile in &mut game.profiles {
            if profile.package_loader == thunderstore_engine::ecosystem::LoaderKind::Lovely
                && profile.install_rules.is_empty()
            {
                profile.install_rules.push(
                    serde_json::from_value(serde_json::json!({
                        "route": "mods", "trackingMethod": "subdir-no-flatten",
                        "isDefaultLocation": true
                    }))
                    .expect("Lovely install route"),
                );
            }
        }
    }
    ecosystem
});

pub fn download_lock_path(dir: &Path) -> PathBuf {
    mod_lease_dir().join(format!(
        "{}.lock",
        launch::hash(dir.to_string_lossy().as_bytes())
    ))
}

fn mod_lease_dir() -> PathBuf {
    let cache = crate::platform::home()
        .unwrap_or_else(std::env::temp_dir)
        .join(".cache");
    crate::storage::application_dir(&cache).join("mod-leases")
}

fn steam_mods_dir(root: &Path) -> PathBuf {
    let current = root.join("raesir/mods");
    let previous = root.join("exposed-games/mods");
    if current.is_dir() || !previous.is_dir() {
        current
    } else {
        previous
    }
}

pub fn download_game_running(dir: &Path) -> bool {
    launch::game_running(dir)
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("mod worker runtime")
    });
    &RUNTIME
}

/// A deliberate debug-only fixture can launch a real game on isolated-gui.
/// Other fixture actions remain disabled, and Steam requires the private env file.
pub fn diagnostic_launch_enabled() -> bool {
    cfg!(debug_assertions)
        && std::env::var_os("ISOLATED_GUI_SESSION").is_some()
        && std::env::var_os("RAESIR_MODS_TEST_LAUNCH").is_some_and(|v| v == "1")
        && std::env::var_os("RAESIR_MODS_TEST_ENV").is_some()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    pub community: String,
    pub installed: usize,
    pub launchable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledMod {
    /// Provider-qualified ID; Thunderstore packages use Owner-Name.
    pub id: String,
    pub name: String,
    pub owner: String,
    pub version: String,
    pub enabled: bool,
    pub local: bool,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub automatic: bool,
    #[serde(default)]
    pub hexium: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub source: String,
    pub path: PathBuf,
    pub installed: Vec<InstalledMod>,
    pub active: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub description: String,
    pub version: String,
    pub page: String,
    pub icon: String,
    pub downloads: u64,
    pub deprecated: bool,
    pub categories: Vec<String>,
    #[serde(default = "thunderstore_source")]
    pub source: String,
}

fn thunderstore_source() -> String {
    "Thunderstore".into()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatalogOrder {
    #[default]
    All,
    Trending,
    Downloads,
}

#[derive(Default)]
pub struct CatalogPage {
    pub packages: Vec<Package>,
    pub next: Option<u32>,
    pub warnings: Vec<String>,
}

pub fn can_discover_mods(game: &LibraryGame) -> bool {
    !game.xbox_console_only
        && !game.is_demo
        && game.is_game != Some(false)
        && matches!(
            game.store.as_str(),
            "steam" | "epic" | "epic_v2" | "xbox" | "ea" | "ubisoft" | "wargaming" | "gog"
        )
}

pub fn local_game_folder(game: &LibraryGame) -> Option<PathBuf> {
    game.installations
        .iter()
        .filter(|install| {
            install.os == crate::model::Os::host()
                && matches!(install.state.as_str(), "installed" | "external")
        })
        .map(|install| PathBuf::from(&install.path))
        .find(|path| path.is_absolute() && path.is_dir())
}

pub fn can_install_gamebanana(game: &LibraryGame) -> bool {
    deadlock::matches(game) && crate::catalog::local(&game.installations)
}

pub fn check_gamebanana_install(game: &LibraryGame) -> Result<(), &'static str> {
    if deadlock::matches(game) {
        can_install_gamebanana(game)
            .then_some(())
            .ok_or("Install the game on this device first.")
    } else {
        check_modde_install(game)
    }
}

pub fn can_browse_mods(game: &LibraryGame) -> bool {
    game.mods.is_some() || can_discover_mods(game)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModFile {
    pub id: u64,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub community: String,
    pub selected: String,
    pub profiles: Vec<Profile>,
    pub packages: Arc<Vec<Package>>,
    #[serde(default)]
    pub nexus_url: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl Snapshot {
    pub fn uses_smapi(&self) -> bool {
        self.community == stardew::DOMAIN
    }
}

struct Catalog {
    updated: Instant,
    index: Arc<PackageIndex>,
    packages: Arc<Vec<Package>>,
}

pub struct Manager {
    pub data: PathBuf,
    app_data: PathBuf,
    cache: PathBuf,
    catalogs: Mutex<HashMap<String, Catalog>>,
    operation: Arc<Mutex<()>>,
    active: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    leases: PathBuf,
    overlay_disabled: bool,
}

pub fn community(game: &LibraryGame) -> Option<&'static str> {
    if game.xbox_console_only && game.store == "xbox" {
        return None;
    }
    if deadlock::matches(game) {
        return Some(deadlock::DOMAIN);
    }
    if sneakout::matches(game) {
        return Some(sneakout::DOMAIN);
    }
    if let Some(recipe) = recipes::for_game(game) {
        return Some(&recipe.id);
    }
    if stardew::matches(game) {
        return Some(stardew::DOMAIN);
    }
    ECOSYSTEM
        .games()
        .find(|candidate| {
            candidate.distributions.iter().any(|distribution| {
                distribution.identifier == game.id
                    && match game.store.as_str() {
                        "steam" => distribution.platform == "steam",
                        "epic" | "epic_v2" => distribution.platform == "epic-games-store",
                        "xbox" => distribution.platform == "xbox-game-pass",
                        "ea" => distribution.platform == "origin",
                        _ => false,
                    }
            })
        })
        .map(|g| g.slug.as_str())
}

impl Manager {
    pub fn new(data: &Path, cache: &Path) -> Self {
        Self {
            data: std::env::var_os("RAESIR_MODS_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| data.join("mods")),
            app_data: data.to_path_buf(),
            cache: cache.join("mods"),
            catalogs: Mutex::new(HashMap::new()),
            operation: Arc::new(Mutex::new(())),
            active: Default::default(),
            leases: mod_lease_dir(),
            overlay_disabled: std::env::var_os("RAESIR_DISABLE_OVERLAY").is_some(),
        }
    }

    pub fn overlay_support(&self) -> OverlaySupport {
        overlay::support(&self.app_data)
    }

    pub fn overlay_enabled(&self) -> bool {
        !self.overlay_disabled && self.overlay_support().ready()
    }

    #[cfg(test)]
    pub(super) fn disable_overlay_for_test(&mut self) {
        self.overlay_disabled = true;
    }

    pub fn overwrite_dir(&self, game: &LibraryGame) -> Option<PathBuf> {
        let game_dir = local_game_folder(game)?;
        Some(overlay::OverlayDirs::for_game(&self.data, &game_dir).overwrite())
    }

    pub fn overwrite_summary(&self, game: &LibraryGame) -> OverwriteSummary {
        let Some(dir) = self.overwrite_dir(game) else {
            return OverwriteSummary::default();
        };
        overlay::overwrite_summary(&dir)
    }

    pub fn clear_overwrite(&self, game: &LibraryGame) -> Result<(), String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let game_dir = local_game_folder(game).ok_or("Install the game on this device first.")?;
        let canonical = game_dir.canonicalize().map_err(|e| e.to_string())?;
        let _lease = self.game_lease(&canonical)?;
        if launch::game_running(&canonical) || overlay::is_ours_mounted(&self.data, &canonical) {
            return Err("Close the game before clearing its overwrite folder".into());
        }
        let dir = overlay::OverlayDirs::for_game(&self.data, &canonical).overwrite();
        overlay::clear_overwrite(&dir).map_err(|e| format!("Could not clear overwrite folder: {e}"))
    }

    pub fn has_modded_launch(&self, game: &LibraryGame) -> bool {
        launch::direct::available_with_manager(game, self)
    }

    fn client(&self, community: &str) -> Result<ThunderstoreClient, String> {
        ThunderstoreClient::builder()
            .community(community)
            .cache_dir(self.cache.join(community))
            .download_concurrency(4)
            .download_timeout(Duration::from_secs(45))
            .build()
            .map_err(|e| e.to_string())
    }

    fn catalog(
        &self,
        community: &str,
        refresh: bool,
    ) -> Result<(Arc<PackageIndex>, Arc<Vec<Package>>), String> {
        if !refresh
            && let Some(catalog) = self
                .catalogs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(community)
            && catalog.updated.elapsed() < Duration::from_secs(1800)
        {
            return Ok((catalog.index.clone(), catalog.packages.clone()));
        }
        if crate::http::network_disabled() {
            return Err("Mod networking is disabled in this diagnostic profile".into());
        }
        let client = self.client(community)?;
        let manifest = if refresh {
            runtime().block_on(client.refresh_index())
        } else {
            runtime().block_on(client.get_manifest())
        };
        let index = Arc::new(manifest.map_err(|e| e.to_string())?);
        let mut packages = (0..index.len())
            .filter_map(|i| {
                let package = index.get_package_at(i)?;
                let version = package.latest_version()?;
                if version.is_active == Some(false) {
                    return None;
                }
                let id = package.full_name.as_ref()?;
                let (owner, _) = id.split_once('-')?;
                Some(Package {
                    id: id.clone(),
                    name: package.name.clone().unwrap_or_else(|| id.clone()),
                    owner: owner.into(),
                    description: version.description.clone().unwrap_or_default(),
                    version: version.version_number.clone().unwrap_or_default(),
                    page: format!(
                        "https://thunderstore.io/c/{community}/p/{}/",
                        id.replace('-', "/")
                    ),
                    icon: version.icon.clone().unwrap_or_default(),
                    downloads: package
                        .versions
                        .iter()
                        .map(|v| v.downloads.unwrap_or(0) as u64)
                        .sum(),
                    deprecated: package.is_deprecated.unwrap_or(false),
                    categories: package.categories.clone(),
                    source: thunderstore_source(),
                })
            })
            .collect::<Vec<_>>();
        packages.sort_by(|a, b| {
            b.downloads
                .cmp(&a.downloads)
                .then_with(|| a.name.cmp(&b.name))
        });
        let packages = Arc::new(packages);
        let _ = crate::storage::write_json(&self.thunderstore_cache_path(community), &*packages);
        self.catalogs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                community.into(),
                Catalog {
                    updated: Instant::now(),
                    index: index.clone(),
                    packages: packages.clone(),
                },
            );
        Ok((index, packages))
    }

    fn thunderstore_cache_path(&self, community: &str) -> PathBuf {
        self.cache
            .join("thunderstore")
            .join(format!("{community}.json"))
    }

    fn cached_thunderstore_packages(&self, community: &str, refresh: bool) -> Option<Arc<Vec<Package>>> {
        if !refresh
            && let Some(catalog) = self
                .catalogs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(community)
            && catalog.updated.elapsed() < Duration::from_secs(1800)
        {
            return Some(catalog.packages.clone());
        }
        let path = self.thunderstore_cache_path(community);
        let fresh = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(1800));
        if (!refresh && fresh) || crate::http::network_disabled() {
            let bytes = fs::read(&path).ok()?;
            let packages: Vec<Package> = serde_json::from_slice(&bytes).ok()?;
            return Some(Arc::new(packages));
        }
        None
    }

    fn own_path(&self, community: &str) -> Option<PathBuf> {
        self.own_profile_path(community, &self.selected_id(community))
    }

    fn own_profile_path(&self, community: &str, profile: &str) -> Option<PathBuf> {
        let root = self.profile_root(community, profile);
        let pointer: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("current.json")).ok()?).ok()?;
        let revision = pointer["revision"].as_str()?;
        if revision.is_empty()
            || !revision
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        let storage = pointer["storage"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| root.clone());
        if storage != root
            && !crate::platform::local_sources().iter().any(|s| {
                // Saved pointers from before the rename remain valid; both
                // roots must pass the same namespace and community checks.
                ["raesir/mods", "exposed-games/mods"]
                    .iter()
                    .any(|directory| {
                        let base = Path::new(&s.path).join(directory);
                        let suffix = if profiles::is_default_profile(profile) {
                            PathBuf::from(community)
                        } else {
                            PathBuf::from(community).join("profiles").join(profile)
                        };
                        if profiles::is_default_profile(profile) && base.join(community) == storage
                        {
                            return true;
                        }
                        let Ok(relative) = storage.strip_prefix(&base) else {
                            return false;
                        };
                        let mut parts = relative.components();
                        parts
                            .next()
                            .and_then(|p| p.as_os_str().to_str())
                            .is_some_and(|tag| {
                                tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                            && parts.as_path() == suffix
                    })
            })
        {
            return None;
        }
        let path = storage.join("revisions").join(revision);
        path.canonicalize().ok().filter(|p| p.is_dir())
    }

    fn revisions_dir(&self, game: &LibraryGame) -> Result<PathBuf, String> {
        let slug = community(game).ok_or("Thunderstore does not list this game")?;
        self.revisions_dir_for(game, &self.selected_id(slug))
    }

    fn revisions_dir_for(&self, game: &LibraryGame, id: &str) -> Result<PathBuf, String> {
        let slug = community(game).ok_or("Unsupported mod community")?;
        // Flatpak Steam cannot read another application's private data directory.
        // Keep its profiles inside its own data root, without broadening sandbox
        // permissions or copying plugins into the game's installation.
        if game.store == "steam"
            && let Some(install) = game
                .installations
                .iter()
                .find(|i| i.os == crate::model::Os::host())
            && let Some(root) = crate::runtime::steam_client_root(Path::new(&install.library))
            && root
                .components()
                .any(|c| c.as_os_str() == "com.valvesoftware.Steam")
        {
            fs::create_dir_all(&self.data).map_err(|e| e.to_string())?;
            let namespace = launch::hash(
                self.data
                    .canonicalize()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .as_bytes(),
            );
            let root = steam_mods_dir(&root).join(namespace).join(slug);
            return Ok(if profiles::is_default_profile(id) {
                root
            } else {
                root.join("profiles").join(id)
            }
            .join("revisions"));
        }
        Ok(self.profile_root(slug, id).join("revisions"))
    }

    pub fn summary(&self, game: &LibraryGame) -> Option<Summary> {
        let community = community(game)?;
        if stardew::matches(game) && !self.data.join(community).is_dir() {
            return None;
        }
        let profiles = self.profiles(community);
        let selected = self.selected(community, &profiles);
        let installed = selected.map_or(0, |p| p.installed.len());
        let local = if stardew::matches(game) {
            stardew::smapi_target(game).is_some()
        } else {
            crate::catalog::local(&game.installations)
        };
        Some(Summary {
            community: community.into(),
            installed,
            launchable: local && selected.is_some_and(|p| p.installed.iter().any(|m| m.enabled)),
        })
    }

    pub fn snapshot(&self, game: &LibraryGame, refresh: bool) -> Result<Snapshot, String> {
        let community = community(game).ok_or("Mods are not supported for this game")?;
        self.registry(community)?;
        let (packages, mut warnings, nexus_url) = if let Some(recipe) = recipes::for_game(game) {
            let (packages, warnings) = self.noita_catalog(game, refresh)?;
            (
                packages,
                warnings,
                Some(nexus::browse_url(&recipe.nexus_domain)),
            )
        } else if stardew::matches(game) {
            (self.stardew_profile_packages()?, Vec::new(), None)
        } else if deadlock::matches(game) {
            (Arc::default(), Vec::new(), None)
        } else if sneakout::matches(game) {
            let (packages, warnings) = self.sneakout_catalog(game, refresh)?;
            (packages, warnings, None)
        } else {
            let ((ts_packages, mut warnings), (hexium_packages, hexium_warning)) =
                std::thread::scope(|scope| {
                    let ts = scope.spawn(|| {
                        if let Some(packages) =
                            self.cached_thunderstore_packages(community, refresh)
                        {
                            (packages, Vec::new())
                        } else {
                            match self.catalog(community, refresh) {
                                Ok((_, packages)) => (packages, Vec::new()),
                                Err(error) => {
                                    let stale = fs::read(self.thunderstore_cache_path(community))
                                        .ok()
                                        .and_then(|bytes| {
                                            serde_json::from_slice::<Vec<Package>>(&bytes).ok()
                                        })
                                        .map(Arc::new);
                                    (
                                        stale.unwrap_or_default(),
                                        vec![format!("Thunderstore could not load: {error}")],
                                    )
                                }
                            }
                        }
                    });
                    let hx = scope.spawn(|| {
                        if let Some(packages) = self.cached_hexium_packages(community, refresh) {
                            (Some(packages), None)
                        } else if self.hexium_has_community(community, refresh).unwrap_or(false) {
                            match self.hexium_catalog(community, refresh) {
                                Ok((_, packages)) => (Some(packages), None),
                                Err(error) => {
                                    let stale = fs::read(self.hexium_cache_path(community))
                                        .ok()
                                        .and_then(|bytes| {
                                            serde_json::from_slice::<Vec<Package>>(&bytes).ok()
                                        })
                                        .map(Arc::new);
                                    (stale, Some(format!("Hexium could not load: {error}")))
                                }
                            }
                        } else {
                            (None, None)
                        }
                    });
                    (
                        ts.join().unwrap_or_else(|_| (Arc::default(), Vec::new())),
                        hx.join().unwrap_or((None, None)),
                    )
                });
            if let Some(warning) = hexium_warning {
                warnings.push(warning);
            }
            let packages = match hexium_packages {
                Some(hx) if !hx.is_empty() && !ts_packages.is_empty() => {
                    let mut combined = Vec::with_capacity(ts_packages.len() + hx.len());
                    let mut ts = ts_packages.iter();
                    let mut hx = hx.iter();
                    loop {
                        match (ts.next(), hx.next()) {
                            (Some(a), Some(b)) => {
                                combined.push(a.clone());
                                combined.push(b.clone());
                            }
                            (Some(a), None) => {
                                combined.push(a.clone());
                                combined.extend(ts.cloned());
                                break;
                            }
                            (None, Some(b)) => {
                                combined.push(b.clone());
                                combined.extend(hx.cloned());
                                break;
                            }
                            (None, None) => break,
                        }
                    }
                    Arc::new(combined)
                }
                Some(hx) if !hx.is_empty() => hx,
                _ => ts_packages,
            };
            (packages, warnings, None)
        };
        warnings.extend(self.update_warnings(game));
        let profiles = self.profiles(community);
        let selected = self
            .selected(community, &profiles)
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "raesir".into());
        Ok(Snapshot {
            community: community.into(),
            profiles,
            selected,
            packages,
            nexus_url,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_upstream_store_ids_without_guessing_from_titles() {
        let mut game = crate::catalog::entry("steam", "3527290", "Unknown name", vec![], "fixture");
        assert_eq!(community(&game), Some("peak"));
        game.store = "epic".into();
        assert!(community(&game).is_none());
        game.store = "steam".into();
        game.id = "0".into();
        game.title = "PEAK".into();
        assert!(community(&game).is_none());
    }
    #[test]
    fn revision_pointer_cannot_escape_the_managed_profile_root() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager {
            data: dir.path().join("mods"),
            app_data: dir.path().to_path_buf(),
            cache: dir.path().join("cache"),
            catalogs: Mutex::new(HashMap::new()),
            operation: Arc::new(Mutex::new(())),
            active: Default::default(),
            leases: dir.path().join("leases"),
            overlay_disabled: true,
        };
        fs::create_dir_all(manager.data.join("peak")).unwrap();
        crate::storage::write_json(
            &manager.data.join("peak/current.json"),
            &serde_json::json!({"revision":"../../outside"}),
        )
        .unwrap();
        assert!(manager.own_path("peak").is_none());
    }
}
