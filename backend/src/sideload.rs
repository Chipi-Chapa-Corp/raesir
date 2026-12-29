use crate::{
    catalog, discovery,
    emulation::{
        self, LaunchKind,
        catalog::{definition, definition_profile, expand_argv, split_command_args},
        detect::SystemEnv,
        scan::{ScannedRom, scan_directory},
    },
    model::{ActionTarget, GameAction, Installation, LibraryGame, Os},
    storage, util,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "sideloaded.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SideloadStore {
    #[serde(default)]
    pub games: Vec<SideloadGame>,
    #[serde(default)]
    pub rom_folders: Vec<RomFolder>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_roms: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rom_overrides: BTreeMap<String, RomOverride>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SideloadGame {
    pub id: String,
    pub title: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default)]
    pub os: Os,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RomFolder {
    pub id: String,
    pub name: String,
    pub emulator_id: String,
    pub profile_id: String,
    pub emulator_name: String,
    pub platform_name: String,
    #[serde(default)]
    pub launch_kind: LaunchKind,
    pub executable: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flatpak_id: Option<String>,
    pub args_template: String,
    pub directory: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rom_glob: Option<String>,
    #[serde(default = "default_true")]
    pub scan_subfolders: bool,
    #[serde(default)]
    pub os: Os,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RomOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_template: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmulatedEditInfo {
    pub rom_id: String,
    pub rom_path: String,
    pub folder_id: String,
    pub emulator_name: String,
    pub platform_name: String,
    pub title: String,
    pub default_args_template: String,
    pub custom_args_template: Option<String>,
    pub cover: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SrmImportSummary {
    pub config_path: String,
    pub folders_added: usize,
    pub folders_updated: usize,
    pub games_found: usize,
    pub errors: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

pub fn load(data_dir: &Path) -> SideloadStore {
    let path = store_path(data_dir);
    let Ok(bytes) = fs::read(&path) else {
        return SideloadStore::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save(data_dir: &Path, store: &SideloadStore) -> Result<(), String> {
    storage::write_json(&store_path(data_dir), store)
}

pub fn rom_id_for_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let key = if cfg!(windows) {
        normalized.to_ascii_lowercase()
    } else {
        normalized
    };
    let digest = Sha256::digest(key.as_bytes());
    digest[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub fn upsert_game(data_dir: &Path, mut game: SideloadGame) -> Result<SideloadGame, String> {
    game.title = game.title.trim().to_owned();
    game.target = game.target.trim().to_owned();
    game.args = game.args.trim().to_owned();
    game.working_dir = game
        .working_dir
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    game.cover = game
        .cover
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    if game.title.is_empty() {
        return Err("Enter a title for the game".into());
    }
    if game.target.is_empty() {
        return Err("Choose an executable, script, or game folder".into());
    }
    if !Path::new(&game.target).exists() {
        return Err("The selected target path does not exist".into());
    }
    if game.os == Os::Unknown {
        game.os = Os::host();
    }
    if game.id.trim().is_empty() {
        game.id = new_id();
    }

    let mut store = load(data_dir);
    if let Some(existing) = store.games.iter_mut().find(|entry| entry.id == game.id) {
        *existing = game.clone();
    } else {
        store.games.push(game.clone());
    }
    save(data_dir, &store)?;
    Ok(game)
}

pub fn upsert_rom_folder(data_dir: &Path, mut folder: RomFolder) -> Result<(RomFolder, usize), String> {
    folder.directory = folder.directory.trim().to_owned();
    folder.executable = folder.executable.trim().to_owned();
    folder.args_template = folder.args_template.trim().to_owned();
    folder.emulator_name = folder.emulator_name.trim().to_owned();
    folder.platform_name = folder.platform_name.trim().to_owned();
    folder.flatpak_id = folder
        .flatpak_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    folder.rom_glob = folder
        .rom_glob
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    if folder.directory.is_empty() || !Path::new(&folder.directory).is_dir() {
        return Err("Choose an existing ROM folder".into());
    }
    if folder.launch_kind == LaunchKind::Flatpak {
        if folder.flatpak_id.is_none() {
            return Err("Enter a Flatpak application ID for the emulator".into());
        }
        if folder.executable.is_empty() {
            folder.executable = "flatpak".into();
        }
    } else if folder.executable.is_empty() {
        return Err("Choose an emulator executable".into());
    }
    if folder.args_template.is_empty() {
        folder.args_template = "{ImagePath}".into();
    }
    if folder.emulator_name.is_empty() {
        folder.emulator_name = definition(&folder.emulator_id)
            .map(|d| d.name.to_owned())
            .unwrap_or_else(|| "Custom".into());
    }
    if folder.platform_name.is_empty() {
        folder.platform_name = definition_profile(&folder.emulator_id, &folder.profile_id)
            .map(|p| p.platform_name.to_owned())
            .unwrap_or_else(|| "Emulated".into());
    }
    if folder.name.trim().is_empty() {
        folder.name = format!("{} · {}", folder.emulator_name, folder.platform_name);
    }
    if folder.os == Os::Unknown {
        folder.os = Os::host();
    }
    if folder.id.trim().is_empty() {
        folder.id = new_id();
    }
    if let Some(glob) = &folder.rom_glob {
        crate::emulation::glob::RomGlob::parse(glob)?;
    }

    let scanned = scan_folder_roms(&folder);
    let mut store = load(data_dir);
    let restored_ids: Vec<String> = scanned.iter().map(|r| rom_id_for_path(&r.path)).collect();
    store
        .removed_roms
        .retain(|removed| !restored_ids.contains(removed));

    if let Some(existing) = store
        .rom_folders
        .iter_mut()
        .find(|entry| entry.id == folder.id)
    {
        *existing = folder.clone();
    } else {
        store.rom_folders.push(folder.clone());
    }
    save(data_dir, &store)?;
    Ok((folder, scanned.len()))
}

pub fn remove_rom_folder(data_dir: &Path, folder_id: &str) -> Result<bool, String> {
    let mut store = load(data_dir);
    let before = store.rom_folders.len();
    store.rom_folders.retain(|folder| folder.id != folder_id);
    let removed = store.rom_folders.len() != before;
    if removed {
        save(data_dir, &store)?;
    }
    Ok(removed)
}

pub fn remove_entry(data_dir: &Path, key: &str) -> Result<bool, String> {
    let mut store = load(data_dir);
    let changed = if let Some(id) = key.strip_prefix("sideload:") {
        if id.starts_with("steam-shortcut-") {
            if !store.removed_roms.iter().any(|removed| removed == id) {
                store.removed_roms.push(id.to_owned());
            }
            true
        } else {
            let before = store.games.len();
            store.games.retain(|g| g.id != id);
            store.games.len() != before
        }
    } else if let Some(rom_id) = key.strip_prefix("emulated:") {
        if !store.removed_roms.iter().any(|id| id == rom_id) {
            store.removed_roms.push(rom_id.to_owned());
        }
        store.rom_overrides.remove(rom_id);
        true
    } else {
        false
    };
    if changed {
        save(data_dir, &store)?;
    }
    Ok(changed)
}

pub fn update_emulated_override(
    data_dir: &Path,
    rom_id: &str,
    mut override_entry: RomOverride,
) -> Result<(), String> {
    override_entry.title = override_entry
        .title
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    override_entry.cover = override_entry
        .cover
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    override_entry.args_template = override_entry
        .args_template
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let mut store = load(data_dir);
    if override_entry == RomOverride::default() {
        store.rom_overrides.remove(rom_id);
    } else {
        store.rom_overrides.insert(rom_id.to_owned(), override_entry);
    }
    save(data_dir, &store)
}

pub fn find_sideload_game(data_dir: &Path, key: &str) -> Option<SideloadGame> {
    let id = key.strip_prefix("sideload:")?;
    load(data_dir).games.into_iter().find(|g| g.id == id)
}

pub fn find_emulated_entry(data_dir: &Path, key: &str) -> Option<EmulatedEditInfo> {
    let target_id = key.strip_prefix("emulated:")?;
    let store = load(data_dir);
    for folder in &store.rom_folders {
        for rom in scan_folder_roms(folder) {
            let rom_id = rom_id_for_path(&rom.path);
            if rom_id == target_id {
                let ov = store.rom_overrides.get(&rom_id);
                return Some(EmulatedEditInfo {
                    rom_id,
                    rom_path: rom.path,
                    folder_id: folder.id.clone(),
                    emulator_name: folder.emulator_name.clone(),
                    platform_name: folder.platform_name.clone(),
                    title: ov
                        .and_then(|o| o.title.clone())
                        .unwrap_or(rom.title),
                    default_args_template: folder.args_template.clone(),
                    custom_args_template: ov.and_then(|o| o.args_template.clone()),
                    cover: ov.and_then(|o| o.cover.clone()).or(rom.cover),
                });
            }
        }
    }
    None
}

pub fn import_srm(
    data_dir: &Path,
    config_path: Option<&Path>,
) -> Result<SrmImportSummary, String> {
    let env = SystemEnv;
    let path = match config_path {
        Some(p) => p.to_path_buf(),
        None => emulation::find_config_file(&env).ok_or_else(|| {
            "Could not find Steam ROM Manager's userConfigurations.json automatically".to_owned()
        })?,
    };
    let scan = emulation::load_config(&path)?;
    let mut store = load(data_dir);
    let mut summary = SrmImportSummary {
        config_path: scan.config_path,
        errors: scan.errors,
        ..Default::default()
    };

    for parser in scan.parsers {
        if !Path::new(&parser.rom_directory).is_dir() {
            summary.errors.push(format!(
                "{}: ROM folder does not exist ({})",
                parser.title, parser.rom_directory
            ));
            continue;
        }
        let norm_dir = normalize_dir_key(&parser.rom_directory);
        let existing_index = store.rom_folders.iter().position(|f| {
            normalize_dir_key(&f.directory) == norm_dir
                && f.emulator_id == parser.definition_id
                && f.rom_glob.as_deref() == Some(parser.rom_glob.as_str())
        });
        let folder = RomFolder {
            id: existing_index
                .map(|i| store.rom_folders[i].id.clone())
                .unwrap_or_else(new_id),
            name: parser.title,
            emulator_id: parser.definition_id,
            profile_id: parser.profile_id,
            emulator_name: parser.emulator_name,
            platform_name: parser.platform_name,
            launch_kind: parser.launch_kind,
            executable: parser.executable,
            flatpak_id: parser.flatpak_id,
            args_template: parser.args_template,
            directory: parser.rom_directory,
            extensions: parser.extensions,
            rom_glob: Some(parser.rom_glob),
            scan_subfolders: true,
            os: Os::host(),
        };
        let roms = scan_folder_roms(&folder);
        summary.games_found += roms.len();
        if let Some(index) = existing_index {
            store.rom_folders[index] = folder;
            summary.folders_updated += 1;
        } else {
            store.rom_folders.push(folder);
            summary.folders_added += 1;
        }
    }
    save(data_dir, &store)?;
    Ok(summary)
}

fn normalize_dir_key(path: &str) -> String {
    let trimmed = path.replace('\\', "/");
    let trimmed = trimmed.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_owned()
    }
}

pub fn scan_folder_roms(folder: &RomFolder) -> Vec<ScannedRom> {
    scan_directory(
        Path::new(&folder.directory),
        &folder.extensions,
        folder.rom_glob.as_deref(),
        folder.scan_subfolders,
    )
}

pub fn catalog_entries(data_dir: &Path) -> Vec<LibraryGame> {
    let store = load(data_dir);
    let mut entries = Vec::new();
    let mut seen_roms = std::collections::HashSet::new();
    for game in &store.games {
        entries.push(sideload_to_catalog(game));
    }
    let mut folders = store.rom_folders.clone();
    for auto in emulation::auto_discovered_rom_folders(data_dir) {
        let key = normalize_dir_key(&auto.directory);
        if !folders
            .iter()
            .any(|f| f.emulator_id == auto.emulator_id && normalize_dir_key(&f.directory) == key)
        {
            folders.push(auto);
        }
    }
    for folder in &folders {
        for rom in scan_folder_roms(folder) {
            let rom_id = rom_id_for_path(&rom.path);
            if store.removed_roms.iter().any(|removed| removed == &rom_id)
                || !seen_roms.insert(rom_id.clone())
            {
                continue;
            }
            let override_entry = store.rom_overrides.get(&rom_id);
            entries.push(emulated_to_catalog(folder, &rom, &rom_id, override_entry));
        }
    }
    entries
}

pub fn hydrate_catalog(data_dir: &Path, catalog_games: &mut Vec<LibraryGame>) {
    catalog_games.retain(|g| !matches!(g.store.as_str(), "sideload" | "emulated"));
    for entry in catalog_entries(data_dir) {
        catalog::merge(catalog_games, entry);
    }
    catalog_games.sort_by_cached_key(|g| (g.title.to_lowercase(), g.key.clone()));
}

pub fn hydrate_report(data_dir: &Path, report: &mut crate::model::Report) {
    hydrate_catalog(data_dir, &mut report.catalog);
    let store = load(data_dir);
    for shortcut in crate::steam::userdata::non_steam_shortcut_games(report, &store.removed_roms) {
        catalog::merge(&mut report.catalog, shortcut);
    }
    report
        .catalog
        .sort_by_cached_key(|g| (g.title.to_lowercase(), g.key.clone()));
}

pub fn emulated_platform_hint(game: &LibraryGame) -> Option<&str> {
    if game.store != "emulated" {
        return None;
    }
    game.client
        .split_once(" · ")
        .map(|(_, platform)| platform.trim())
        .filter(|platform| !platform.is_empty() && *platform != "Emulated")
}

pub fn suggest_title_from_path(path: &Path) -> String {
    let generic_stems = ["start", "run", "launch", "play", "game", "bin", "main"];
    let stem = if path.is_dir() {
        path.file_name().and_then(|s| s.to_str())
    } else {
        let file_stem = path.file_stem().and_then(|s| s.to_str());
        match file_stem {
            Some(s) if generic_stems.contains(&s.to_ascii_lowercase().as_str()) => path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .or(file_stem),
            other => other,
        }
    };
    let raw = stem.unwrap_or_default();
    let cleaned = raw.replace(['_', '-'], " ");
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn resolve_directory_executable(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let ignored_prefixes = [
        "unins",
        "uninstall",
        "crash",
        "unitycrashhandler",
        "vcredist",
        "dxsetup",
        "redist",
        "setup",
    ];
    let dir_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mut candidates: Vec<(u8, PathBuf)> = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if ignored_prefixes.iter().any(|p| lower.starts_with(p)) {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let is_match = if cfg!(windows) {
            matches!(ext.as_str(), "exe" | "bat" | "cmd")
        } else {
            matches!(ext.as_str(), "appimage" | "sh" | "x86_64" | "bin")
                || is_unix_executable(&path)
                || ext == "exe"
        };
        if !is_match {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let priority = if !dir_name.is_empty() && stem == dir_name {
            0
        } else if matches!(ext.as_str(), "appimage" | "x86_64" | "sh")
            || (cfg!(windows) && ext == "exe")
        {
            1
        } else if ext == "exe" {
            3
        } else {
            2
        };
        candidates.push((priority, path));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().next().map(|(_, path)| path)
}

#[cfg(unix)]
fn is_unix_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_unix_executable(_path: &Path) -> bool {
    false
}

fn wrap_host_command(
    program: String,
    args: Vec<String>,
    cwd: Option<String>,
) -> (String, Vec<String>, Option<String>) {
    if cfg!(target_os = "linux")
        && Path::new("/.flatpak-info").is_file()
        && !program.starts_with("/app/")
        && program != "flatpak-spawn"
    {
        let mut spawn_args = vec!["--host".to_owned()];
        if let Some(dir) = &cwd {
            spawn_args.push(format!("--directory={dir}"));
        }
        spawn_args.push(program);
        spawn_args.extend(args);
        ("flatpak-spawn".to_owned(), spawn_args, None)
    } else {
        (program, args, cwd)
    }
}

fn sideload_launch_action(game: &SideloadGame) -> Option<GameAction> {
    if game.os != Os::host() && game.os != Os::Unknown {
        return None;
    }
    let target = Path::new(&game.target);
    let executable = if target.is_dir() {
        resolve_directory_executable(target)?
    } else if target.is_file() {
        target.to_path_buf()
    } else {
        return None;
    };
    let cwd = game
        .working_dir
        .clone()
        .filter(|d| Path::new(d).is_dir())
        .or_else(|| {
            if target.is_dir() {
                Some(target.to_string_lossy().into_owned())
            } else {
                executable
                    .parent()
                    .filter(|p| p.is_dir())
                    .map(|p| p.to_string_lossy().into_owned())
            }
        });
    let extra_args = split_command_args(&game.args);
    let ext = executable
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let (program, args) = if !cfg!(windows) && ext == "sh" && !is_unix_executable(&executable) {
        let mut args = vec![executable.to_string_lossy().into_owned()];
        args.extend(extra_args);
        ("/bin/sh".to_owned(), args)
    } else if !cfg!(windows) && ext == "exe" {
        let runner = discovery::program("umu-run").or_else(|| discovery::program("wine"))?;
        let mut args = vec![executable.to_string_lossy().into_owned()];
        args.extend(extra_args);
        (runner, args)
    } else {
        (executable.to_string_lossy().into_owned(), extra_args)
    };

    let (program, args, cwd) = wrap_host_command(program, args, cwd);

    Some(GameAction {
        client: "Sideloaded".into(),
        target: ActionTarget::Command {
            program,
            args,
            env: BTreeMap::new(),
            cwd,
        },
        note: None,
    })
}

fn sideload_to_catalog(game: &SideloadGame) -> LibraryGame {
    let target = Path::new(&game.target);
    let exists = target.exists();
    let install_path = game
        .working_dir
        .clone()
        .filter(|d| Path::new(d).is_dir())
        .or_else(|| {
            if target.is_dir() {
                Some(game.target.clone())
            } else {
                target
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
            }
        })
        .unwrap_or_else(|| game.target.clone());
    let os = if game.os == Os::Unknown {
        Os::host()
    } else {
        game.os
    };
    let install = Installation {
        library: "sideload".into(),
        path: install_path,
        os,
        state: if exists {
            "installed".into()
        } else {
            "files_missing".into()
        },
        last_seen: util::unix_now(),
    };
    let mut item = catalog::entry("sideload", &game.id, &game.title, vec![install], "sideload");
    item.in_library = true;
    item.client = "Sideloaded".into();
    item.cover = game.cover.clone();
    item.launch = sideload_launch_action(game);
    item
}

fn emulated_launch_action(
    folder: &RomFolder,
    rom_path: &str,
    title: &str,
    args_override: Option<&str>,
) -> Option<GameAction> {
    if folder.os != Os::host() && folder.os != Os::Unknown {
        return None;
    }
    if !Path::new(rom_path).is_file() {
        return None;
    }
    let template = args_override.unwrap_or(&folder.args_template);
    let expanded = expand_argv(template, rom_path, &folder.executable, title);

    let (program, args, cwd) = match folder.launch_kind {
        LaunchKind::Flatpak => {
            if cfg!(windows) {
                return None;
            }
            let flatpak_id = folder.flatpak_id.as_deref()?;
            let flatpak_bin =
                discovery::program("flatpak").unwrap_or_else(|| "flatpak".to_owned());
            let mut full_args = vec!["run".to_owned()];
            if let Some(def) = definition(&folder.emulator_id) {
                full_args.extend(def.flatpak_extra_args.iter().map(|s| (*s).to_owned()));
            }
            full_args.push(flatpak_id.to_owned());
            full_args.extend(expanded);
            (flatpak_bin, full_args, None)
        }
        LaunchKind::Native => {
            let exe = if Path::new(&folder.executable).is_file() {
                folder.executable.clone()
            } else {
                discovery::program(&folder.executable)?
            };
            let cwd = Path::new(&exe)
                .parent()
                .filter(|p| p.is_dir())
                .map(|p| p.to_string_lossy().into_owned());
            wrap_host_command(exe, expanded, cwd)
        }
    };

    Some(GameAction {
        client: folder.emulator_name.clone(),
        target: ActionTarget::Command {
            program,
            args,
            env: BTreeMap::new(),
            cwd,
        },
        note: None,
    })
}

fn emulated_to_catalog(
    folder: &RomFolder,
    rom: &ScannedRom,
    rom_id: &str,
    override_entry: Option<&RomOverride>,
) -> LibraryGame {
    let title = override_entry
        .and_then(|o| o.title.as_deref())
        .unwrap_or(&rom.title);
    let os = if folder.os == Os::Unknown {
        Os::host()
    } else {
        folder.os
    };
    let install = Installation {
        library: format!("emulated:{}", folder.id),
        path: rom.path.clone(),
        os,
        state: if Path::new(&rom.path).is_file() {
            "installed".into()
        } else {
            "files_missing".into()
        },
        last_seen: util::unix_now(),
    };
    let mut item = catalog::entry(
        "emulated",
        rom_id,
        title,
        vec![install],
        &format!("emulated:{}", folder.id),
    );
    item.in_library = true;
    item.client = if folder.platform_name.is_empty() || folder.platform_name == "Emulated" {
        folder.emulator_name.clone()
    } else {
        format!("{} · {}", folder.emulator_name, folder.platform_name)
    };
    item.cover = override_entry
        .and_then(|o| o.cover.clone())
        .or_else(|| rom.cover.clone());
    item.launch = emulated_launch_action(
        folder,
        &rom.path,
        title,
        override_entry.and_then(|o| o.args_template.as_deref()),
    );
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sideload_game_persists_edits_launches_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let game_dir = dir.path().join("MyIndieGame");
        fs::create_dir_all(&game_dir).unwrap();
        let script = game_dir.join("launch.sh");
        fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        let cover = game_dir.join("cover.png");
        fs::write(&cover, b"\x89PNG\r\n\x1a\n").unwrap();

        let saved = upsert_game(
            dir.path(),
            SideloadGame {
                id: String::new(),
                title: "My Indie Game".into(),
                target: script.to_string_lossy().into_owned(),
                args: "--fullscreen --scale=2".into(),
                working_dir: Some(game_dir.to_string_lossy().into_owned()),
                cover: Some(cover.to_string_lossy().into_owned()),
                os: Os::host(),
            },
        )
        .unwrap();

        let entries = catalog_entries(dir.path());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].store, "sideload");
        assert_eq!(entries[0].title, "My Indie Game");
        assert_eq!(
            entries[0].cover.as_deref(),
            Some(cover.to_string_lossy().as_ref())
        );
        assert!(entries[0].launch.is_some());

        let mut edited = saved.clone();
        edited.title = "My Indie Game DX".into();
        upsert_game(dir.path(), edited).unwrap();
        assert_eq!(catalog_entries(dir.path())[0].title, "My Indie Game DX");

        assert!(remove_entry(dir.path(), &format!("sideload:{}", saved.id)).unwrap());
        assert!(catalog_entries(dir.path()).is_empty());
    }

    #[test]
    fn rom_folder_scans_nintendo_roms_supports_overrides_and_srm_import() {
        let dir = tempfile::tempdir().unwrap();
        let emu = dir.path().join("Eden.AppImage");
        fs::write(&emu, b"fake").unwrap();
        let roms = dir.path().join("roms/switch");
        fs::create_dir_all(roms.join("Mario Wonder")).unwrap();
        let rom_file = roms.join("Mario Wonder/Super Mario Bros Wonder (USA) [BASE].nsp");
        fs::write(&rom_file, b"rom").unwrap();
        fs::write(
            roms.join("Mario Wonder/Super Mario Bros Wonder (USA) [UPD].nsp"),
            b"upd",
        )
        .unwrap();

        let (folder, count) = upsert_rom_folder(
            dir.path(),
            RomFolder {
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
                directory: roms.to_string_lossy().into_owned(),
                extensions: vec!["nsp".into(), "xci".into()],
                rom_glob: None,
                scan_subfolders: true,
                os: Os::host(),
            },
        )
        .unwrap();
        assert_eq!(count, 1);

        let entries = catalog_entries(dir.path());
        assert_eq!(entries.len(), 1);
        let game = &entries[0];
        assert_eq!(game.store, "emulated");
        assert_eq!(game.title, "Super Mario Bros Wonder");
        assert_eq!(game.client, "Eden · Nintendo Switch");
        assert_eq!(emulated_platform_hint(game), Some("Nintendo Switch"));
        assert!(matches!(
            &game.launch.as_ref().unwrap().target,
            ActionTarget::Command { program, args, .. }
                if program == &emu.to_string_lossy()
                && args == &["-f", "-g", &rom_file.to_string_lossy()]
        ));

        update_emulated_override(
            dir.path(),
            &game.id,
            RomOverride {
                title: Some("Super Mario Bros. Wonder".into()),
                cover: None,
                args_template: Some("-g {ImagePath}".into()),
            },
        )
        .unwrap();
        let updated = catalog_entries(dir.path());
        assert_eq!(updated[0].title, "Super Mario Bros. Wonder");
        assert!(matches!(
            &updated[0].launch.as_ref().unwrap().target,
            ActionTarget::Command { args, .. } if args == &["-g", &rom_file.to_string_lossy()]
        ));

        assert!(remove_entry(dir.path(), &game.key).unwrap());
        assert!(catalog_entries(dir.path()).is_empty());

        let srm_cfg = dir.path().join("userConfigurations.json");
        fs::write(
            &srm_cfg,
            serde_json::json!([{
                "parserType": "Glob",
                "configTitle": "Switch - Eden",
                "steamCategory": "${Nintendo Switch}",
                "romDirectory": roms.to_string_lossy(),
                "executable": { "path": emu.to_string_lossy() },
                "executableArgs": "-f -g \"${filePath}\"",
                "parserInputs": { "glob": "${title}/@(*[BASE]*.nsp|*.xci)" },
                "disabled": false
            }])
            .to_string(),
        )
        .unwrap();
        remove_rom_folder(dir.path(), &folder.id).unwrap();
        let imported = import_srm(dir.path(), Some(&srm_cfg)).unwrap();
        assert_eq!(imported.folders_added, 1);
        assert_eq!(imported.games_found, 1);
    }
}
