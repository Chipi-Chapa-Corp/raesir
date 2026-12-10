use super::*;
use crate::details::{Details, ModMetadata};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
};
use thunderstore_engine::profile::launch::{LaunchMode, Runtime};

pub(super) const DOMAIN: &str = "sneakout";
pub(super) const SOURCE: &str = "Raesir";
pub(super) const STEAM_ID: &str = "2410490";
pub(super) const EXECUTABLE: &str = "Sneak Out.exe";

const REPOSITORY: &str = "chelokot/sneak-out-patches";
const OWNER: &str = "chelokot";
const MANIFEST_STATE: &str = "sneakout-mods.json";
const EASTER_EGGS_OPTION_ID: &str = "globe-launch";
const BEPINEX_URL: &str = "https://builds.bepinex.dev/projects/bepinex_be/755/BepInEx-Unity.IL2CPP-win-x64-6.0.0-be.755%2B3fab71a.zip";
const BEPINEX_SHA256: &str = "3616d6a67f5f595973ec4aa7bd7edaf7f799d5bb9926f7146a6dcc7b4abf478f";
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
struct RemoteMod {
    option_id: String,
    label: String,
    details: String,
    category: String,
    #[serde(default)]
    stable: bool,
    #[serde(default)]
    project_relative_path: String,
    assembly_name: String,
    #[serde(default)]
    config_relative_path: Option<String>,
    #[serde(default)]
    default_config_template_path: Option<String>,
    #[serde(default)]
    cover_relative_path: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct SupportedBuild {
    steam_build_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    package: InstalledMod,
    option_id: String,
    assembly_name: String,
    dll_sha256: String,
    #[serde(default)]
    config_relative_path: Option<String>,
    #[serde(default)]
    default_config_template_path: Option<String>,
    revision: String,
}

struct RemoteCatalog {
    revision: String,
    mods: Vec<RemoteMod>,
    supported_build: Option<SupportedBuild>,
}

pub(super) struct SneakOutUpdatePlan {
    revision: String,
    targets: Vec<RemoteMod>,
}

impl SneakOutUpdatePlan {
    pub(super) fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    pub(super) fn apply(
        self,
        manager: &Manager,
        pending: &Path,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let mut entries = read_entries(pending)?;
        let mut updated = Vec::new();
        for remote in self.targets {
            if cancel.load(Ordering::Relaxed) {
                return Err("Deferred: Application is closing".into());
            }
            let Some(existing) = entries.iter().find(|entry| entry.option_id == remote.option_id)
            else {
                continue;
            };
            let dll_bytes = manager.download_sneakout_dll(&self.revision, &remote.assembly_name)?;
            let new_sha = sha256_hex(&dll_bytes);
            if new_sha == existing.dll_sha256 {
                continue;
            }
            let config_bytes = match (&remote.config_relative_path, &remote.default_config_template_path) {
                (Some(_), Some(template)) => {
                    Some(manager.download_sneakout_raw(&self.revision, template)?)
                }
                _ => None,
            };
            apply_mod_files(
                pending,
                &mut entries,
                &self.revision,
                &remote,
                &dll_bytes,
                config_bytes.as_deref(),
            )?;
            updated.push(package_id(&remote.option_id));
        }
        if !updated.is_empty() {
            crate::storage::write_json(&pending.join(MANIFEST_STATE), &entries)?;
        }
        Ok(updated)
    }
}

pub(super) fn matches(game: &LibraryGame) -> bool {
    game.store == "steam" && game.id == STEAM_ID
}

pub(super) fn installed(path: &Path) -> Result<Vec<InstalledMod>, String> {
    Ok(read_entries(path)?
        .into_iter()
        .map(|entry| entry.package)
        .collect())
}

fn package_id(option_id: &str) -> String {
    format!("raesir:{option_id}")
}

fn short_revision(sha: &str) -> String {
    let prefix: String = sha.chars().take(7).collect();
    if prefix.is_empty() {
        "latest".into()
    } else {
        prefix
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn safe_relative_path(path: &str) -> Option<&Path> {
    let candidate = Path::new(path);
    if path.is_empty() || candidate.is_absolute() {
        return None;
    }
    candidate
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
        .then_some(candidate)
}

fn valid_sha(sha: &str) -> bool {
    (7..=64).contains(&sha.len()) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn format_category(raw: &str) -> String {
    match raw {
        "core" => "Core".into(),
        "performance" => "Performance".into(),
        "gameplay" => "Gameplay".into(),
        "quality-of-life" => "Quality of life".into(),
        "progression" => "Progression".into(),
        "debug" => "Debug".into(),
        other => other.replace('-', " "),
    }
}

fn display_metadata(remote: &RemoteMod) -> (String, String, Vec<String>) {
    if remote.option_id == EASTER_EGGS_OPTION_ID {
        return (
            "Easter Eggs".into(),
            "Adds hidden Easter eggs to Sneak Out.".into(),
            vec!["Gameplay".into()],
        );
    }
    let mut categories = vec![format_category(&remote.category)];
    if !remote.stable {
        categories.push("Experimental".into());
    }
    (remote.label.clone(), remote.details.clone(), categories)
}

fn mod_page(remote: &RemoteMod, revision: &str) -> String {
    if remote.option_id == EASTER_EGGS_OPTION_ID
        || safe_relative_path(&remote.project_relative_path).is_none()
    {
        return format!("https://github.com/{REPOSITORY}");
    }
    format!(
        "https://github.com/{REPOSITORY}/blob/{revision}/{}",
        remote.project_relative_path
    )
}

fn raw_asset_url(revision: &str, relative_path: &str) -> Option<String> {
    if !valid_sha(revision) {
        return None;
    }
    let rel = safe_relative_path(relative_path)?;
    let normalized = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    Some(format!(
        "https://raw.githubusercontent.com/{REPOSITORY}/{revision}/{normalized}"
    ))
}

fn mod_cover(remote: &RemoteMod, revision: &str) -> String {
    remote
        .cover_relative_path
        .as_deref()
        .and_then(|path| raw_asset_url(revision, path))
        .unwrap_or_default()
}

fn to_package(remote: &RemoteMod, revision: &str) -> Option<Package> {
    if !recipes::safe_name(&remote.option_id) || !recipes::safe_name(&remote.assembly_name) {
        return None;
    }
    let (name, description, categories) = display_metadata(remote);
    Some(Package {
        id: package_id(&remote.option_id),
        name,
        owner: OWNER.into(),
        description,
        version: short_revision(revision),
        page: mod_page(remote, revision),
        icon: mod_cover(remote, revision),
        downloads: 0,
        deprecated: false,
        categories,
        source: SOURCE.into(),
    })
}

fn read_entries(path: &Path) -> Result<Vec<Entry>, String> {
    match fs::read(path.join(MANIFEST_STATE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("Could not read Sneak Out profile: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn read_installed_build_id(game_dir: &Path) -> Option<String> {
    let steamapps = game_dir.parent()?.parent()?;
    let manifest = fs::read_to_string(steamapps.join(format!("appmanifest_{STEAM_ID}.acf"))).ok()?;
    let document = crate::vdf::parse(&manifest).ok()?;
    document
        .get("AppState")
        .and_then(|state| state.get("buildid"))
        .and_then(|value| value.text())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn build_warning(game: &LibraryGame, supported: Option<&SupportedBuild>) -> Option<String> {
    let supported = supported?;
    let game_dir = local_game_folder(game)?;
    let installed = read_installed_build_id(&game_dir)?;
    (installed != supported.steam_build_id).then(|| {
        format!(
            "Sneak Out is on Steam build {installed}, while the mod catalog targets build {}; some mods may need updates.",
            supported.steam_build_id
        )
    })
}

fn apply_mod_files(
    pending: &Path,
    entries: &mut Vec<Entry>,
    revision: &str,
    remote: &RemoteMod,
    dll_bytes: &[u8],
    config_bytes: Option<&[u8]>,
) -> Result<(), String> {
    if !recipes::safe_name(&remote.option_id) || !recipes::safe_name(&remote.assembly_name) {
        return Err("Invalid Sneak Out mod identifier".into());
    }
    let dll_rel = Path::new("BepInEx/plugins").join(format!("{}.dll", remote.assembly_name));
    let dll_dest = archive::destination(pending, &dll_rel)?;
    if let Some(parent) = dll_dest.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&dll_dest, dll_bytes).map_err(|error| error.to_string())?;

    if let (Some(config_rel), Some(bytes)) = (remote.config_relative_path.as_deref(), config_bytes)
    {
        let rel = safe_relative_path(config_rel).ok_or("Invalid Sneak Out config path")?;
        let config_dest = archive::destination(pending, rel)?;
        if !config_dest.exists() {
            if let Some(parent) = config_dest.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            fs::write(&config_dest, bytes).map_err(|error| error.to_string())?;
        }
    }

    let (name, _, _) = display_metadata(remote);
    let id = package_id(&remote.option_id);
    let enabled = entries
        .iter()
        .find(|entry| entry.option_id == remote.option_id)
        .is_none_or(|entry| entry.package.enabled);
    let entry = Entry {
        package: InstalledMod {
            id: id.clone(),
            name,
            owner: OWNER.into(),
            version: short_revision(revision),
            enabled,
            local: false,
            dependencies: Vec::new(),
            automatic: false,
            hexium: false,
        },
        option_id: remote.option_id.clone(),
        assembly_name: remote.assembly_name.clone(),
        dll_sha256: sha256_hex(dll_bytes),
        config_relative_path: remote.config_relative_path.clone(),
        default_config_template_path: remote.default_config_template_path.clone(),
        revision: revision.to_owned(),
    };
    entries.retain(|existing| existing.option_id != remote.option_id);
    entries.push(entry);
    Ok(())
}

fn update_ini_setting(content: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
    let header = format!("[{section}]");
    let section_start = match lines.iter().position(|line| line.trim() == header) {
        Some(index) => index,
        None => {
            if !lines.is_empty() && !lines.last().unwrap().is_empty() {
                lines.push(String::new());
            }
            lines.push(header);
            lines.len() - 1
        }
    };
    let section_end = lines[section_start + 1..]
        .iter()
        .position(|line| {
            let trimmed = line.trim();
            trimmed.starts_with('[') && trimmed.ends_with(']')
        })
        .map_or(lines.len(), |offset| section_start + 1 + offset);

    let key_line = lines[section_start + 1..section_end].iter().position(|line| {
        line.split_once('=')
            .is_some_and(|(lhs, _)| lhs.trim() == key)
    });
    let replacement = format!("{key} = {value}");
    if let Some(offset) = key_line {
        lines[section_start + 1 + offset] = replacement;
    } else {
        lines.insert(section_start + 1, replacement);
    }
    format!("{}\n", lines.join("\n").trim_end_matches('\n'))
}

fn configure_bepinex_for_proton(root: &Path) -> Result<(), String> {
    let path = root.join("BepInEx/config/BepInEx.cfg");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let original = fs::read_to_string(&path).unwrap_or_default();
    let updated = update_ini_setting(&original, "Logging.Console", "Enabled", "false");
    let updated = update_ini_setting(
        &updated,
        "IL2CPP",
        "PreloadIL2CPPInteropAssemblies",
        "false",
    );
    fs::write(&path, updated).map_err(|error| error.to_string())
}

fn valid_bepinex_root(root: &Path) -> bool {
    root.join("BepInEx/core/BepInEx.Unity.IL2CPP.dll").is_file() && root.join("winhttp.dll").is_file()
}

fn collect_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    fn visit(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_symlink() {
                return Err(format!(
                    "Refusing to stage symbolic link {}",
                    entry.path().display()
                ));
            }
            if kind.is_dir() {
                visit(&entry.path(), files)?;
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(root, &mut files)?;
    files.sort();
    Ok(files)
}

fn assemble_stage_tree(
    bepinex_root: &Path,
    profile: &Path,
    target: &Path,
    proton: bool,
) -> Result<(), String> {
    let entries = read_entries(profile)?;
    let enabled_assemblies: Vec<String> = entries
        .into_iter()
        .filter(|entry| entry.package.enabled)
        .map(|entry| entry.assembly_name)
        .collect();
    if enabled_assemblies.is_empty() {
        return Err("This profile has no enabled Sneak Out mods".into());
    }
    install::copy_profile(bepinex_root, target)?;
    let plugins_dir = target.join("BepInEx/plugins");
    fs::create_dir_all(&plugins_dir).map_err(|error| error.to_string())?;
    for assembly_name in &enabled_assemblies {
        if !recipes::safe_name(assembly_name) {
            return Err("Invalid Sneak Out mod assembly in profile".into());
        }
        let file_name = format!("{assembly_name}.dll");
        let source = profile.join("BepInEx/plugins").join(&file_name);
        if !source.is_file() {
            return Err(format!(
                "Reinstall {assembly_name} to restore its missing plugin DLL"
            ));
        }
        fs::copy(&source, plugins_dir.join(&file_name)).map_err(|error| error.to_string())?;
    }
    let profile_config = profile.join("BepInEx/config");
    if profile_config.is_dir() {
        let target_config = target.join("BepInEx/config");
        fs::create_dir_all(&target_config).map_err(|error| error.to_string())?;
        install::copy_profile(&profile_config, &target_config)?;
    }
    if proton {
        configure_bepinex_for_proton(target)?;
    }
    Ok(())
}

impl Manager {
    fn sneakout_head_revision(&self, refresh: bool) -> Result<String, String> {
        let url = format!("https://api.github.com/repos/{REPOSITORY}/commits/main");
        let value = if refresh {
            self.refresh_provider_json(&url)?
        } else {
            self.provider_json(&url, false)?
        };
        let sha = value["sha"]
            .as_str()
            .filter(|sha| valid_sha(sha))
            .ok_or("Invalid Sneak Out mod catalog revision")?;
        Ok(sha.to_owned())
    }

    fn sneakout_remote_catalog(&self, refresh: bool) -> Result<RemoteCatalog, String> {
        let revision = self.sneakout_head_revision(refresh)?;
        let manifest_url = format!(
            "https://raw.githubusercontent.com/{REPOSITORY}/{revision}/runtime_mods_manifest.json"
        );
        let manifest_value = self.provider_json(&manifest_url, false)?;
        let mods: Vec<RemoteMod> = serde_json::from_value(manifest_value)
            .map_err(|error| format!("Invalid Sneak Out mod catalog: {error}"))?;
        let build_url = format!(
            "https://raw.githubusercontent.com/{REPOSITORY}/{revision}/supported_game_build.json"
        );
        let supported_build = self
            .provider_json(&build_url, false)
            .ok()
            .and_then(|value| serde_json::from_value::<SupportedBuild>(value).ok());
        Ok(RemoteCatalog {
            revision,
            mods,
            supported_build,
        })
    }

    fn download_sneakout_raw(&self, revision: &str, relative_path: &str) -> Result<Vec<u8>, String> {
        let url = raw_asset_url(revision, relative_path)
            .ok_or("Invalid Sneak Out catalog revision or asset path")?;
        self.download_cached_https(&url, "sneakout/downloads")
    }

    fn download_sneakout_dll(&self, revision: &str, assembly_name: &str) -> Result<Vec<u8>, String> {
        if !recipes::safe_name(assembly_name) {
            return Err("Invalid Sneak Out mod assembly name".into());
        }
        self.download_sneakout_raw(revision, &format!("artifacts/runtime_mods/{assembly_name}.dll"))
    }

    fn download_cached_https(&self, url: &str, subdir: &str) -> Result<Vec<u8>, String> {
        let parsed = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
        if parsed.scheme() != "https" {
            return Err("Mod downloads require HTTPS".into());
        }
        let root = self.cache.join(subdir);
        fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let path = root.join(launch::hash(url.as_bytes()));
        if path.is_file() {
            return fs::read(&path).map_err(|error| error.to_string());
        }
        if crate::http::network_disabled() {
            return Err("Mod networking is disabled".into());
        }
        let response = providers::http()?
            .get(url)
            .timeout(Duration::from_secs(120))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|error| error.to_string())?;
        if response.url().scheme() != "https" {
            return Err("Mod download redirected away from HTTPS".into());
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_DOWNLOAD_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
            return Err("Mod download exceeds 128 MiB".into());
        }
        if bytes.is_empty() {
            return Err("Mod download was empty".into());
        }
        let mut temp = tempfile::NamedTempFile::new_in(&root).map_err(|error| error.to_string())?;
        std::io::Write::write_all(&mut temp, &bytes).map_err(|error| error.to_string())?;
        temp.persist(&path).map_err(|error| error.to_string())?;
        Ok(bytes)
    }

    pub(super) fn ensure_sneakout_bepinex(&self) -> Result<PathBuf, String> {
        let root = self.cache.join("sneakout/bepinex").join(BEPINEX_SHA256);
        if valid_bepinex_root(&root) {
            return Ok(root);
        }
        let bytes = self.download_cached_https(BEPINEX_URL, "sneakout/archives")?;
        let actual = sha256_hex(&bytes);
        if actual != BEPINEX_SHA256 {
            return Err(format!(
                "BepInEx IL2CPP checksum mismatch: expected {BEPINEX_SHA256}, received {actual}"
            ));
        }
        let parent = root.parent().ok_or("Invalid BepInEx cache path")?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let temp_zip = tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
        fs::write(temp_zip.path(), &bytes).map_err(|error| error.to_string())?;
        let pending = tempfile::Builder::new()
            .prefix("bepinex-")
            .tempdir_in(parent)
            .map_err(|error| error.to_string())?;
        archive::extract(temp_zip.path(), pending.path())?;
        if !valid_bepinex_root(pending.path()) {
            return Err("Downloaded BepInEx IL2CPP archive is incomplete".into());
        }
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::rename(pending.keep(), &root).map_err(|error| error.to_string())?;
        Ok(root)
    }

    pub(super) fn sneakout_catalog(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<(Arc<Vec<Package>>, Vec<String>), String> {
        let mut warnings = Vec::new();
        let mut packages = match self.sneakout_remote_catalog(refresh) {
            Ok(catalog) => {
                if let Some(warning) = build_warning(game, catalog.supported_build.as_ref()) {
                    warnings.push(warning);
                }
                catalog
                    .mods
                    .iter()
                    .filter_map(|remote| to_package(remote, &catalog.revision))
                    .collect::<Vec<_>>()
            }
            Err(error) => {
                warnings.push(format!("Raesir Sneak Out catalog could not load: {error}"));
                Vec::new()
            }
        };
        if let Some(profile) = self.own_path(DOMAIN) {
            for entry in read_entries(&profile)? {
                if !packages.iter().any(|p| p.id == entry.package.id) {
                    packages.push(Package {
                        id: entry.package.id,
                        name: entry.package.name,
                        owner: entry.package.owner,
                        description: "Installed Sneak Out mod".into(),
                        version: entry.package.version,
                        page: format!("https://github.com/{REPOSITORY}"),
                        icon: String::new(),
                        downloads: 0,
                        deprecated: false,
                        categories: Vec::new(),
                        source: SOURCE.into(),
                    });
                }
            }
        }
        Ok((Arc::new(packages), warnings))
    }

    pub(super) fn sneakout_details(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<Details, String> {
        let option_id = id
            .strip_prefix("raesir:")
            .filter(|value| recipes::safe_name(value))
            .ok_or("Invalid Sneak Out mod identifier")?;
        let catalog = self.sneakout_remote_catalog(false)?;
        let remote = catalog
            .mods
            .iter()
            .find(|item| item.option_id == option_id)
            .ok_or("This Sneak Out mod is no longer listed")?;
        let package = to_package(remote, &catalog.revision).ok_or("Invalid Sneak Out mod entry")?;
        let markdown = format!(
            "{}\n\nManaged by Raesir from `{REPOSITORY}`. BepInEx 6 IL2CPP is staged automatically when launching modded, keeping the vanilla game directory clean.",
            package.description
        );
        let mut html = String::new();
        pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new(&markdown));
        Ok(Details {
            key: format!("{}:{id}", game.key),
            title: package.name,
            store_url: Some(package.page.clone()),
            description: package.description,
            description_blocks: crate::details::rich::parse(&html, &package.page),
            description_html: Some(html),
            developers: vec![OWNER.into()],
            genres: package.categories,
            mod_metadata: Some(ModMetadata {
                version: package.version,
                ..Default::default()
            }),
            updated: crate::util::unix_now(),
            ..Default::default()
        })
    }

    pub(super) fn install_sneakout(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<Snapshot, String> {
        install::changes_allowed()?;
        let option_id = id
            .strip_prefix("raesir:")
            .filter(|value| recipes::safe_name(value))
            .ok_or("Invalid Sneak Out mod identifier")?;
        let catalog = self.sneakout_remote_catalog(false)?;
        let remote = catalog
            .mods
            .iter()
            .find(|item| item.option_id == option_id)
            .ok_or("This Sneak Out mod is no longer listed")?;
        let dll_bytes = self.download_sneakout_dll(&catalog.revision, &remote.assembly_name)?;
        let config_bytes = match (&remote.config_relative_path, &remote.default_config_template_path) {
            (Some(_), Some(template)) => {
                Some(self.download_sneakout_raw(&catalog.revision, template)?)
            }
            _ => None,
        };
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let _lease = self.profile_lease(DOMAIN)?;
        self.registry(DOMAIN)?;
        let selected = self.selected_id(DOMAIN);
        let revisions = self.revisions_dir(game)?;
        fs::create_dir_all(&revisions).map_err(|error| error.to_string())?;
        let pending = tempfile::Builder::new()
            .prefix("pending-")
            .tempdir_in(&revisions)
            .map_err(|error| error.to_string())?;
        if let Some(source) = self.own_profile_path(DOMAIN, &selected) {
            install::copy_profile(&source, pending.path())?;
        }
        let mut entries = read_entries(pending.path())?;
        apply_mod_files(
            pending.path(),
            &mut entries,
            &catalog.revision,
            remote,
            &dll_bytes,
            config_bytes.as_deref(),
        )?;
        crate::storage::write_json(&pending.path().join(MANIFEST_STATE), &entries)?;
        install::commit(&self.profile_root(DOMAIN, &selected), pending)?;
        self.prune_revisions(DOMAIN);
        self.snapshot(game, false)
    }

    pub(super) fn uninstall_sneakout(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<Snapshot, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let _lease = self.profile_lease(DOMAIN)?;
        self.registry(DOMAIN)?;
        let selected = self.selected_id(DOMAIN);
        let revisions = self.revisions_dir(game)?;
        fs::create_dir_all(&revisions).map_err(|error| error.to_string())?;
        let pending = tempfile::Builder::new()
            .prefix("pending-")
            .tempdir_in(&revisions)
            .map_err(|error| error.to_string())?;
        if let Some(source) = self.own_profile_path(DOMAIN, &selected) {
            install::copy_profile(&source, pending.path())?;
        }
        let mut entries = read_entries(pending.path())?;
        let index = entries
            .iter()
            .position(|entry| entry.package.id == id)
            .ok_or("This mod is missing from the selected profile")?;
        let removed = entries.remove(index);
        if recipes::safe_name(&removed.assembly_name) {
            let dll = pending
                .path()
                .join("BepInEx/plugins")
                .join(format!("{}.dll", removed.assembly_name));
            if dll.exists() {
                fs::remove_file(dll).map_err(|error| error.to_string())?;
            }
        }
        crate::storage::write_json(&pending.path().join(MANIFEST_STATE), &entries)?;
        install::commit(&self.profile_root(DOMAIN, &selected), pending)?;
        self.prune_revisions(DOMAIN);
        self.snapshot(game, false)
    }

    pub(super) fn sneakout_update_plan(
        &self,
        source: &Path,
        refreshed: &mut HashSet<String>,
    ) -> Result<SneakOutUpdatePlan, String> {
        let entries = read_entries(source)?;
        if entries.is_empty() {
            return Ok(SneakOutUpdatePlan {
                revision: String::new(),
                targets: Vec::new(),
            });
        }
        let key = format!("raesir:{DOMAIN}");
        let catalog = self.sneakout_remote_catalog(!refreshed.contains(&key))?;
        refreshed.insert(key);
        let mut targets = Vec::new();
        for entry in entries {
            if entry.revision == catalog.revision {
                continue;
            }
            if let Some(remote) = catalog
                .mods
                .iter()
                .find(|item| item.option_id == entry.option_id)
            {
                targets.push(remote.clone());
            }
        }
        Ok(SneakOutUpdatePlan {
            revision: catalog.revision,
            targets,
        })
    }

    pub(super) fn stage_or_overlay_sneakout(
        &self,
        profile: &Path,
        game_dir: &Path,
        runtime: Runtime,
        receipt_dir: &Path,
    ) -> Result<Option<overlay::OverlayMount>, String> {
        let bepinex = self.ensure_sneakout_bepinex()?;
        let proton = runtime == Runtime::Proton;
        if self.overlay_enabled() {
            let layer_dir = receipt_dir.join("overlay-layer");
            overlay::remove_any(&layer_dir).map_err(|error| error.to_string())?;
            fs::create_dir_all(&layer_dir).map_err(|error| error.to_string())?;
            assemble_stage_tree(&bepinex, profile, &layer_dir, proton)?;
            let doorstop_cfg = layer_dir.join("doorstop_config.ini");
            if doorstop_cfg.is_file() {
                let text = fs::read_to_string(&doorstop_cfg).map_err(|error| error.to_string())?;
                fs::write(&doorstop_cfg, launch::disable_doorstop(&text))
                    .map_err(|error| error.to_string())?;
            }
            self.stage_mirror(profile, game_dir, &layer_dir, &[], receipt_dir)?;
            let dirs = overlay::OverlayDirs::for_game(&self.data, game_dir);
            let mounted = overlay::mount(&self.app_data, &self.data, &dirs, game_dir, &[layer_dir])?;
            return Ok(Some(mounted));
        }
        let mirror = tempfile::tempdir().map_err(|error| error.to_string())?;
        assemble_stage_tree(&bepinex, profile, mirror.path(), proton)?;
        let files = collect_files(mirror.path())?;
        self.stage_mirror(profile, game_dir, mirror.path(), &files, receipt_dir)?;
        Ok(None)
    }

    pub(super) fn sneakout_launch_args(
        game_dir: &Path,
        runtime: Runtime,
        mode: LaunchMode,
        extra_args: &[String],
    ) -> Vec<String> {
        let mut args = if mode == LaunchMode::Modded {
            let target = game_dir.join("BepInEx/core/BepInEx.Unity.IL2CPP.dll");
            let rendered = if runtime == Runtime::Proton {
                format!("Z:{}", target.to_string_lossy().replace('\\', "/"))
            } else {
                target.to_string_lossy().replace('\\', "/")
            };
            vec![
                "--doorstop-enabled".into(),
                "true".into(),
                "--doorstop-target-assembly".into(),
                rendered,
            ]
        } else {
            vec!["--doorstop-enabled".into(), "false".into()]
        };
        args.extend(extra_args.iter().cloned());
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Installation, Os};

    fn sneakout_game(root: &Path) -> LibraryGame {
        crate::catalog::entry(
            "steam",
            STEAM_ID,
            "Sneak Out",
            vec![Installation {
                library: String::new(),
                path: root.to_str().unwrap().to_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "test",
        )
    }

    #[test]
    fn matches_only_steam_sneak_out() {
        let game = crate::catalog::entry("steam", "2410490", "Any title", vec![], "test");
        assert!(matches(&game));
        assert_eq!(community(&game), Some(DOMAIN));
        let other = crate::catalog::entry("epic", "2410490", "Sneak Out", vec![], "test");
        assert!(!matches(&other));
    }

    #[test]
    fn globe_launch_is_exposed_as_spoiler_free_easter_eggs_mod() {
        let remote = RemoteMod {
            option_id: "globe-launch".into(),
            label: "Globe Launch".into(),
            details: "Launches the lobby globe after six players hit it.".into(),
            category: "gameplay".into(),
            stable: true,
            project_relative_path: "mods/globe_launch/GlobeLaunch.csproj".into(),
            assembly_name: "SneakOut.GlobeLaunch".into(),
            config_relative_path: Some("BepInEx/config/chelokot.sneakout.globe-launch.cfg".into()),
            default_config_template_path: Some("config_templates/runtime_mods/globe-launch.cfg".into()),
            cover_relative_path: Some("covers/easter-eggs.webp".into()),
        };
        let package = to_package(&remote, "5f9b38b1234567890").unwrap();
        assert_eq!(package.id, "raesir:globe-launch");
        assert_eq!(package.name, "Easter Eggs");
        assert_eq!(package.source, "Raesir");
        assert!(!package.description.to_lowercase().contains("globe"));
        assert!(!package.page.contains("globe_launch"));
        assert!(package.icon.ends_with("/covers/easter-eggs.webp"));
    }

    #[test]
    fn regular_mod_maps_categories_and_experimental_tag() {
        let remote = RemoteMod {
            option_id: "expose-bots".into(),
            label: "Expose Bots".into(),
            details: "Adds a [BOT] prefix to bot nicknames.".into(),
            category: "quality-of-life".into(),
            stable: true,
            project_relative_path: "mods/expose_bots/ExposeBots.csproj".into(),
            assembly_name: "SneakOut.ExposeBots".into(),
            config_relative_path: None,
            default_config_template_path: None,
            cover_relative_path: Some("covers/expose-bots.webp".into()),
        };
        let package = to_package(&remote, "5f9b38b1234567890").unwrap();
        assert_eq!(package.id, "raesir:expose-bots");
        assert_eq!(package.name, "Expose Bots");
        assert_eq!(package.version, "5f9b38b");
        assert_eq!(package.categories, vec!["Quality of life"]);
        assert_eq!(package.source, "Raesir");
        assert_eq!(
            package.icon,
            "https://raw.githubusercontent.com/chelokot/sneak-out-patches/5f9b38b1234567890/covers/expose-bots.webp"
        );

        let unsafe_cover = RemoteMod {
            cover_relative_path: Some("../escape.webp".into()),
            ..remote.clone()
        };
        assert!(to_package(&unsafe_cover, "5f9b38b1234567890").unwrap().icon.is_empty());

        let experimental = RemoteMod {
            stable: false,
            ..remote
        };
        assert_eq!(
            to_package(&experimental, "5f9b38b").unwrap().categories,
            vec!["Quality of life", "Experimental"]
        );
    }

    #[test]
    fn ini_update_sets_wine_bepinex_options_idempotently() {
        let temp = tempfile::tempdir().unwrap();
        configure_bepinex_for_proton(temp.path()).unwrap();
        let first = fs::read_to_string(temp.path().join("BepInEx/config/BepInEx.cfg")).unwrap();
        assert!(first.contains("[Logging.Console]\nEnabled = false"));
        assert!(first.contains("[IL2CPP]\nPreloadIL2CPPInteropAssemblies = false"));
        configure_bepinex_for_proton(temp.path()).unwrap();
        let second = fs::read_to_string(temp.path().join("BepInEx/config/BepInEx.cfg")).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn build_warning_flags_steam_build_mismatch() {
        let temp = tempfile::tempdir().unwrap();
        let steamapps = temp.path().join("steamapps");
        let game_dir = steamapps.join("common/Sneak Out");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(
            steamapps.join("appmanifest_2410490.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\"2410490\"\n\t\"buildid\"\t\"27058887\"\n}\n",
        )
        .unwrap();
        let game = sneakout_game(&game_dir);
        let mismatch = build_warning(
            &game,
            Some(&SupportedBuild {
                steam_build_id: "24728288".into(),
            }),
        );
        assert!(mismatch.as_deref().is_some_and(|w| w.contains("27058887") && w.contains("24728288")));
        assert!(
            build_warning(
                &game,
                Some(&SupportedBuild {
                    steam_build_id: "27058887".into(),
                }),
            )
            .is_none()
        );
    }

    #[test]
    fn profile_apply_preserves_user_config_and_stages_reversibly() {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("Sneak Out");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join(EXECUTABLE), b"MZstub").unwrap();

        let mut manager = Manager::new(&temp.path().join("data"), &temp.path().join("cache"));
        manager.disable_overlay_for_test();

        let bepinex = manager.cache.join("sneakout/bepinex").join(BEPINEX_SHA256);
        fs::create_dir_all(bepinex.join("BepInEx/core")).unwrap();
        fs::create_dir_all(bepinex.join("dotnet")).unwrap();
        fs::write(bepinex.join("winhttp.dll"), b"proxy").unwrap();
        fs::write(bepinex.join(".doorstop_version"), b"4.0.0").unwrap();
        fs::write(
            bepinex.join("doorstop_config.ini"),
            "[General]\nenabled = true\ntarget_assembly = BepInEx\\core\\BepInEx.Unity.IL2CPP.dll\n",
        )
        .unwrap();
        fs::write(bepinex.join("BepInEx/core/BepInEx.Unity.IL2CPP.dll"), b"core").unwrap();
        fs::write(bepinex.join("dotnet/coreclr.dll"), b"clr").unwrap();

        let profile = temp.path().join("profile");
        fs::create_dir_all(&profile).unwrap();
        let remote = RemoteMod {
            option_id: "expose-bots".into(),
            label: "Expose Bots".into(),
            details: "Adds [BOT] prefix".into(),
            category: "quality-of-life".into(),
            stable: true,
            project_relative_path: "mods/expose_bots/ExposeBots.csproj".into(),
            assembly_name: "SneakOut.ExposeBots".into(),
            config_relative_path: Some("BepInEx/config/chelokot.sneakout.expose-bots.cfg".into()),
            default_config_template_path: Some("config_templates/runtime_mods/expose-bots.cfg".into()),
            cover_relative_path: None,
        };
        let mut entries = Vec::new();
        apply_mod_files(
            &profile,
            &mut entries,
            "5f9b38b",
            &remote,
            b"dll-v1",
            Some(b"Prefix = [BOT]\n"),
        )
        .unwrap();
        let cfg = profile.join("BepInEx/config/chelokot.sneakout.expose-bots.cfg");
        fs::write(&cfg, b"Prefix = [AI]\n").unwrap();
        apply_mod_files(
            &profile,
            &mut entries,
            "6a0c49c",
            &remote,
            b"dll-v2",
            Some(b"Prefix = [BOT]\n"),
        )
        .unwrap();
        crate::storage::write_json(&profile.join(MANIFEST_STATE), &entries).unwrap();
        assert_eq!(fs::read(&cfg).unwrap(), b"Prefix = [AI]\n");
        assert_eq!(
            fs::read(profile.join("BepInEx/plugins/SneakOut.ExposeBots.dll")).unwrap(),
            b"dll-v2"
        );

        let receipt = manager.stage_dir(&game_dir);
        let overlay = manager
            .stage_or_overlay_sneakout(&profile, &game_dir, Runtime::Proton, &receipt)
            .unwrap();
        assert!(overlay.is_none());
        assert_eq!(
            fs::read(game_dir.join("BepInEx/plugins/SneakOut.ExposeBots.dll")).unwrap(),
            b"dll-v2"
        );
        assert_eq!(
            fs::read(game_dir.join("BepInEx/config/chelokot.sneakout.expose-bots.cfg")).unwrap(),
            b"Prefix = [AI]\n"
        );
        assert!(
            fs::read_to_string(game_dir.join("doorstop_config.ini"))
                .unwrap()
                .contains("enabled = false")
        );
        assert!(
            fs::read_to_string(game_dir.join("BepInEx/config/BepInEx.cfg"))
                .unwrap()
                .contains("PreloadIL2CPPInteropAssemblies = false")
        );

        launch::steam_launch::restore_session(&receipt).unwrap();
        assert!(!game_dir.join("winhttp.dll").exists());
        assert!(!game_dir.join("BepInEx/plugins/SneakOut.ExposeBots.dll").exists());
        assert!(game_dir.join(EXECUTABLE).is_file());
    }

    #[test]
    #[ignore]
    fn live_catalog_install_details_and_uninstall() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Manager::new(&temp.path().join("data"), &temp.path().join("cache"));
        let game = crate::catalog::entry("steam", STEAM_ID, "Sneak Out", vec![], "live");

        let snapshot = manager.snapshot(&game, true).unwrap();
        assert_eq!(snapshot.community, DOMAIN);
        assert!(snapshot.packages.len() >= 27, "got {} packages", snapshot.packages.len());
        let expose_bots = snapshot
            .packages
            .iter()
            .find(|p| p.id == "raesir:expose-bots")
            .expect("expose-bots in live catalog");
        assert_eq!(expose_bots.name, "Expose Bots");
        assert_eq!(expose_bots.source, "Raesir");
        let easter = snapshot
            .packages
            .iter()
            .find(|p| p.id == "raesir:globe-launch")
            .expect("globe-launch in live catalog");
        assert_eq!(easter.name, "Easter Eggs");
        assert!(!easter.description.to_lowercase().contains("globe"));

        let details = manager.details(&game, "raesir:expose-bots").unwrap();
        assert_eq!(details.title, "Expose Bots");
        let easter_details = manager.details(&game, "raesir:globe-launch").unwrap();
        assert_eq!(easter_details.title, "Easter Eggs");
        assert!(!easter_details.description.to_lowercase().contains("globe"));

        let installed = manager.install(&game, "raesir:expose-bots").unwrap();
        assert_eq!(installed.profiles[0].installed.len(), 1);
        assert_eq!(installed.profiles[0].installed[0].id, "raesir:expose-bots");
        assert!(
            installed.profiles[0]
                .path
                .join("BepInEx/plugins/SneakOut.ExposeBots.dll")
                .is_file()
        );
        assert!(
            installed.profiles[0]
                .path
                .join("BepInEx/config/chelokot.sneakout.expose-bots.cfg")
                .is_file()
        );

        let removed = manager.uninstall(&game, "raesir:expose-bots").unwrap();
        assert!(removed.profiles[0].installed.is_empty());
        assert!(
            !removed.profiles[0]
                .path
                .join("BepInEx/plugins/SneakOut.ExposeBots.dll")
                .exists()
        );
    }
}
