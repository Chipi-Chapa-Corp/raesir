//! Bethesda `Plugins.txt` load order, `*Custom.ini` archive invalidation,
//! and crash-safe `FileSwap` backup/restore around launch.
use super::activation;
use super::modde::Target;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const BACKUP_SUFFIX: &str = ".raesir-backup";
const NEW_SUFFIX: &str = ".raesir-new";
const PLUGINS_HEADER: &str =
    "# This file is used by the game to keep track of your downloaded content.";

/// Crash-safe file replacement: restores the original (or deletes a newly
/// created file) when dropped, or on recovery after an interrupted launch.
#[derive(Debug)]
pub struct FileSwap {
    file: PathBuf,
    backup: PathBuf,
    marker: PathBuf,
    had_original: bool,
    armed: bool,
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    file.with_file_name(name)
}

impl FileSwap {
    pub fn recover(file: &Path) -> Result<(), String> {
        let backup = sibling(file, BACKUP_SUFFIX);
        let marker = sibling(file, NEW_SUFFIX);
        if backup.exists() {
            fs::rename(&backup, file)
                .map_err(|e| format!("Could not restore {}: {e}", file.display()))?;
        } else if marker.exists() {
            let _ = super::overlay::remove_any(file);
        }
        let _ = super::overlay::remove_any(&marker);
        Ok(())
    }

    pub fn replace(file: &Path, original: Option<&[u8]>, content: &[u8]) -> Result<Self, String> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
        }
        let mut swap = Self {
            file: file.to_path_buf(),
            backup: sibling(file, BACKUP_SUFFIX),
            marker: sibling(file, NEW_SUFFIX),
            had_original: original.is_some(),
            armed: false,
        };
        match original {
            Some(_) => fs::rename(file, &swap.backup)
                .map_err(|e| format!("Could not back up {}: {e}", file.display()))?,
            None => fs::write(
                &swap.marker,
                b"Raesir created this file for a modded launch.\n",
            )
            .map_err(|e| format!("Could not create backup marker {}: {e}", swap.marker.display()))?,
        }
        swap.armed = true;
        write_atomic(file, content)?;
        Ok(swap)
    }

    pub fn file(&self) -> &Path {
        &self.file
    }
}

impl Drop for FileSwap {
    fn drop(&mut self) {
        if !self.armed {
            let _ = super::overlay::remove_any(&self.marker);
            return;
        }
        if self.had_original {
            let _ = fs::rename(&self.backup, &self.file);
        } else {
            let _ = super::overlay::remove_any(&self.file);
            let _ = super::overlay::remove_any(&self.marker);
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid file path")?;
    fs::create_dir_all(parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    let temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    fs::write(temp.path(), bytes).map_err(|e| e.to_string())?;
    temp.persist(path)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginsLocation {
    Prefix(&'static [&'static str]),
    Install(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BethesdaSpec {
    pub game_id: &'static str,
    pub plugins_location: PluginsLocation,
    /// `true` for `*Name.esp` (Skyrim SE/AE, Fallout 4, Starfield); `false` for plain list (Oblivion, FNV).
    pub star_format: bool,
    pub data_dir: &'static str,
    /// Implicit base-game/DLC masters loaded automatically by the engine.
    pub implicit: &'static [&'static str],
    /// `(My Games subfolder, Custom.ini filename)` when loose-file archive invalidation is needed.
    pub custom_ini: Option<(&'static str, &'static str)>,
    /// Optional `Prefs.ini` relative to `My Games/` requiring `[Launcher] bEnableFileSelection=1`.
    pub prefs_ini: Option<&'static str>,
}

const SKYRIM_IMPLICIT: &[&str] = &[
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
    "ccBGSSSE001-Fish.esm",
    "ccQDRSSE001-SurvivalMode.esl",
    "ccBGSSSE037-Curios.esl",
    "ccBGSSSE025-AdvDSGS.esm",
];

const FALLOUT4_IMPLICIT: &[&str] = &[
    "Fallout4.esm",
    "DLCRobot.esm",
    "DLCworkshop01.esm",
    "DLCCoast.esm",
    "DLCworkshop02.esm",
    "DLCworkshop03.esm",
    "DLCNukaWorld.esm",
];

const STARFIELD_IMPLICIT: &[&str] = &[
    "Starfield.esm",
    "Constellation.esm",
    "OldMars.esm",
    "BlueprintShips-Starfield.esm",
    "SFBGS007.esm",
    "SFBGS008.esm",
    "SFBGS006.esm",
    "SFBGS003.esm",
    "ShatteredSpace.esm",
];

const FNV_IMPLICIT: &[&str] = &["FalloutNV.esm"];
const OBLIVION_IMPLICIT: &[&str] = &["Oblivion.esm"];

pub fn bethesda_spec(game_id: &str) -> Option<BethesdaSpec> {
    match game_id {
        "skyrim-se" | "skyrim-ae" => Some(BethesdaSpec {
            game_id: if game_id == "skyrim-ae" {
                "skyrim-ae"
            } else {
                "skyrim-se"
            },
            plugins_location: PluginsLocation::Prefix(&[
                "Skyrim Special Edition",
                "Skyrim Special Edition GOG",
                "Skyrim Special Edition EPIC",
            ]),
            star_format: true,
            data_dir: "Data",
            implicit: SKYRIM_IMPLICIT,
            custom_ini: None,
            prefs_ini: None,
        }),
        "fallout4" => Some(BethesdaSpec {
            game_id: "fallout4",
            plugins_location: PluginsLocation::Prefix(&["Fallout4"]),
            star_format: true,
            data_dir: "Data",
            implicit: FALLOUT4_IMPLICIT,
            custom_ini: Some(("Fallout4", "Fallout4Custom.ini")),
            prefs_ini: Some("Fallout4/Fallout4Prefs.ini"),
        }),
        "starfield" => Some(BethesdaSpec {
            game_id: "starfield",
            plugins_location: PluginsLocation::Prefix(&["Starfield"]),
            star_format: true,
            data_dir: "Data",
            implicit: STARFIELD_IMPLICIT,
            custom_ini: Some(("Starfield", "StarfieldCustom.ini")),
            prefs_ini: None,
        }),
        "fallout-new-vegas" => Some(BethesdaSpec {
            game_id: "fallout-new-vegas",
            plugins_location: PluginsLocation::Prefix(&["FalloutNV"]),
            star_format: false,
            data_dir: "Data",
            implicit: FNV_IMPLICIT,
            custom_ini: None,
            prefs_ini: None,
        }),
        "oblivion" => Some(BethesdaSpec {
            game_id: "oblivion",
            plugins_location: PluginsLocation::Prefix(&["Oblivion"]),
            star_format: false,
            data_dir: "Data",
            implicit: OBLIVION_IMPLICIT,
            custom_ini: None,
            prefs_ini: None,
        }),
        "oblivion-remastered" => Some(BethesdaSpec {
            game_id: "oblivion-remastered",
            plugins_location: PluginsLocation::Install(
                "OblivionRemastered/Content/Dev/ObvData/Data/Plugins.txt",
            ),
            star_format: false,
            data_dir: "OblivionRemastered/Content/Dev/ObvData/Data",
            implicit: OBLIVION_IMPLICIT,
            custom_ini: None,
            prefs_ini: None,
        }),
        _ => None,
    }
}

pub fn is_bethesda_game(game: &crate::model::LibraryGame) -> bool {
    super::modde::registration(game)
        .is_some_and(|reg| bethesda_spec(reg.game_id).is_some())
}

pub fn is_plugin_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".esp") || lower.ends_with(".esm") || lower.ends_with(".esl")
}

pub fn is_master_plugin(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".esm") || lower.ends_with(".esl")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginListState {
    /// Custom plugin load order (case-preserving plugin filenames).
    #[serde(default)]
    pub order: Vec<String>,
    /// Lowercase plugin filenames explicitly disabled by the user.
    #[serde(default)]
    pub disabled: BTreeSet<String>,
}

impl PluginListState {
    pub fn read(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        crate::storage::write_json(path, self)
    }

    pub fn is_enabled(&self, name: &str) -> bool {
        !self.disabled.contains(&name.to_ascii_lowercase())
    }

    pub fn set_enabled(&mut self, name: &str, enabled: bool) {
        let lower = name.to_ascii_lowercase();
        if enabled {
            self.disabled.remove(&lower);
        } else {
            self.disabled.insert(lower);
        }
    }

    pub fn move_by(&mut self, name: &str, delta: isize) -> bool {
        let Some(from) = self
            .order
            .iter()
            .position(|existing| existing.eq_ignore_ascii_case(name))
        else {
            return false;
        };
        let to = from
            .saturating_add_signed(delta)
            .min(self.order.len().saturating_sub(1));
        if from == to {
            return false;
        }
        let item = self.order.remove(from);
        self.order.insert(to, item);
        true
    }
}

pub fn plugin_state_path(receipt_dir: &Path) -> PathBuf {
    let name = receipt_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    receipt_dir.with_file_name(format!("{name}.plugins.json"))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEntry {
    pub name: String,
    pub mod_id: String,
    pub mod_name: String,
    pub enabled: bool,
    pub master: bool,
}

/// Discovered plugin from an enabled mod.
#[derive(Clone, Debug)]
pub struct ModPluginSource {
    pub plugin_name: String,
    pub mod_id: String,
    pub mod_name: String,
    pub layer_dir: Option<PathBuf>,
}

/// Resolves the ordered list of plugins across enabled mods, filtering implicit
/// base-game masters, keeping masters (`.esm`/`.esl`) before `.esp` plugins,
/// and honoring the user's saved plugin order and enable/disable switches.
pub fn resolve_plugins(
    spec: &BethesdaSpec,
    sources: &[ModPluginSource],
    state: &PluginListState,
) -> Vec<PluginEntry> {
    let implicit: HashSet<String> = spec
        .implicit
        .iter()
        .map(|n| n.to_ascii_lowercase())
        .collect();
    // Deduplicate case-insensitively; later mod in load order wins ownership.
    let mut by_lower: Vec<(String, ModPluginSource)> = Vec::new();
    for source in sources {
        if !is_plugin_file(&source.plugin_name) {
            continue;
        }
        let lower = source.plugin_name.to_ascii_lowercase();
        if implicit.contains(&lower) {
            continue;
        }
        if let Some(pos) = by_lower.iter().position(|(k, _)| k == &lower) {
            by_lower[pos] = (lower, source.clone());
        } else {
            by_lower.push((lower, source.clone()));
        }
    }

    let rank = |lower: &str| -> usize {
        state
            .order
            .iter()
            .position(|name| name.eq_ignore_ascii_case(lower))
            .unwrap_or(usize::MAX)
    };

    let mut entries: Vec<(usize, usize, PluginEntry)> = by_lower
        .into_iter()
        .enumerate()
        .map(|(discovery_idx, (lower, src))| {
            let entry = PluginEntry {
                master: is_master_plugin(&src.plugin_name),
                enabled: state.is_enabled(&src.plugin_name),
                name: src.plugin_name,
                mod_id: src.mod_id,
                mod_name: src.mod_name,
            };
            (rank(&lower), discovery_idx, entry)
        })
        .collect();

    // Masters always load before regular plugins; within each group respect saved order then discovery order.
    entries.sort_by_key(|(saved_rank, discovery_idx, entry)| {
        (!entry.master, *saved_rank, *discovery_idx)
    });
    entries.into_iter().map(|(_, _, e)| e).collect()
}

pub fn render_plugins_txt(
    spec: &BethesdaSpec,
    entries: &[PluginEntry],
    original: &[u8],
) -> Vec<u8> {
    let managed: HashSet<String> = entries
        .iter()
        .map(|e| e.name.to_ascii_lowercase())
        .collect();
    let implicit: HashSet<String> = spec
        .implicit
        .iter()
        .map(|n| n.to_ascii_lowercase())
        .collect();
    let mut out = Vec::new();
    let mut push_line = |bytes: &[u8]| {
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    };
    push_line(PLUGINS_HEADER.as_bytes());
    for raw in original.split(|&b| b == b'\n') {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let stripped = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
        let name = String::from_utf8_lossy(stripped.strip_prefix(b"*").unwrap_or(stripped))
            .trim()
            .to_ascii_lowercase();
        if name.is_empty()
            || name.starts_with('#')
            || managed.contains(&name)
            || implicit.contains(&name)
        {
            continue;
        }
        push_line(stripped);
    }
    for entry in entries {
        match (spec.star_format, entry.enabled) {
            (true, true) => push_line(format!("*{}", entry.name).as_bytes()),
            (true, false) => push_line(entry.name.as_bytes()),
            (false, true) => push_line(entry.name.as_bytes()),
            (false, false) => {}
        }
    }
    out
}

/// Ensures `[Archive]` contains `bInvalidateOlderFiles=1` and
/// `sResourceDataDirsFinal=` while keeping every other line untouched.
/// Returns `None` if already satisfied.
pub fn ensure_archive_invalidation_ini(text: &str) -> Option<String> {
    const KEYS: [(&str, &str); 2] = [
        ("bInvalidateOlderFiles", "1"),
        ("sResourceDataDirsFinal", ""),
    ];
    ensure_ini_section_keys(text, "Archive", &KEYS)
}

pub fn ensure_ini_section_keys(
    text: &str,
    section: &str,
    keys: &[(&str, &str)],
) -> Option<String> {
    let (bom, body) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    };
    let eol = if body.contains('\n') && !body.contains("\r\n") {
        "\n"
    } else {
        "\r\n"
    };
    let mut lines: Vec<String> = body.lines().map(str::to_owned).collect();
    let mut changed = false;

    let header = |l: &str| {
        l.trim()
            .strip_prefix('[')
            .and_then(|r| r.split(']').next())
            .map(str::trim)
            .map(str::to_owned)
    };
    let start = lines
        .iter()
        .position(|l| header(l).is_some_and(|h| h.eq_ignore_ascii_case(section)));
    let Some(start) = start else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{section}]"));
        lines.extend(keys.iter().map(|(k, v)| format!("{k}={v}")));
        return Some(format!("{bom}{}{eol}", lines.join(eol)));
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);

    let mut missing = Vec::new();
    for &(key, value) in keys {
        let mut found = false;
        for line in &mut lines[start + 1..end] {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            if !k.trim().eq_ignore_ascii_case(key) || k.trim_start().starts_with([';', '#']) {
                continue;
            }
            found = true;
            if v.trim() != value {
                *line = format!("{key}={value}");
                changed = true;
            }
        }
        if !found {
            missing.push(format!("{key}={value}"));
        }
    }
    if !missing.is_empty() {
        changed = true;
        let last = (start + 1..end)
            .rev()
            .find(|&i| !lines[i].trim().is_empty())
            .unwrap_or(start);
        for (i, line) in missing.into_iter().enumerate() {
            lines.insert(last + 1 + i, line);
        }
    }
    changed.then(|| format!("{bom}{}{eol}", lines.join(eol)))
}

fn prefix_users(prefix: &Path) -> Vec<(String, PathBuf)> {
    let users = [prefix.join("drive_c/users"), prefix.join("pfx/drive_c/users")]
        .into_iter()
        .find(|p| p.is_dir());
    let Some(users) = users else {
        return Vec::new();
    };
    fs::read_dir(&users)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            if e.file_type().ok()?.is_dir() && !name.eq_ignore_ascii_case("public") {
                Some((name, e.path()))
            } else {
                None
            }
        })
        .collect()
}

fn resolve_plugins_file(target: &Target, spec: &BethesdaSpec) -> Option<PathBuf> {
    match spec.plugins_location {
        PluginsLocation::Install(relative) => Some(activation::join_ci(&target.install, relative)),
        PluginsLocation::Prefix(folders) => {
            #[cfg(windows)]
            {
                let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
                if !local.is_dir() {
                    return None;
                }
                let folder = folders
                    .iter()
                    .map(|f| local.join(f))
                    .find(|p| p.is_dir())
                    .unwrap_or_else(|| local.join(folders[0]));
                return Some(activation::join_ci(&folder, "Plugins.txt"));
            }
            #[cfg(not(windows))]
            {
                let prefix = target.prefix.as_deref()?;
                let users = prefix_users(prefix);
                if users.is_empty() {
                    return None;
                }
                for folder in folders {
                    if let Some((_, home)) = users
                        .iter()
                        .find(|(_, h)| activation::join_ci(h, &format!("AppData/Local/{folder}")).is_dir())
                    {
                        let dir = activation::join_ci(home, &format!("AppData/Local/{folder}"));
                        return Some(activation::join_ci(&dir, "Plugins.txt"));
                    }
                }
                let (_, home) = users
                    .iter()
                    .find(|(n, _)| n == "steamuser")
                    .unwrap_or(&users[0]);
                let preferred = match (spec.game_id, target.store.as_str()) {
                    ("skyrim-se" | "skyrim-ae", "gog") => "Skyrim Special Edition GOG",
                    ("skyrim-se" | "skyrim-ae", "epic" | "epic_v2") => {
                        "Skyrim Special Edition EPIC"
                    }
                    _ => folders[0],
                };
                let dir = activation::join_ci(home, &format!("AppData/Local/{preferred}"));
                Some(activation::join_ci(&dir, "Plugins.txt"))
            }
        }
    }
}

fn resolve_documents_dir(target: &Target, my_games_subfolder: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let _ = (target, my_games_subfolder);
        return crate::platform::home().map(|h| h.join("Documents"));
    }
    #[cfg(not(windows))]
    {
        let prefix = target.prefix.as_deref()?;
        let users = prefix_users(prefix);
        if users.is_empty() {
            return None;
        }
        let docs_of = |home: &Path| {
            ["Documents", "My Documents"]
                .iter()
                .map(|n| home.join(n))
                .find(|p| p.is_dir())
                .unwrap_or_else(|| activation::join_ci(home, "Documents"))
        };
        let (_, home) = users
            .iter()
            .find(|(_, h)| docs_of(h).join("My Games").join(my_games_subfolder).is_dir())
            .or_else(|| users.iter().find(|(n, _)| n == "steamuser"))
            .unwrap_or(&users[0]);
        Some(docs_of(home))
    }
}

/// Guards temporary `Plugins.txt`, `*Custom.ini`, and `*Prefs.ini` edits around
/// a modded launch. Dropping restores every modified file cleanly.
#[derive(Debug)]
pub struct BethesdaLaunchGuard {
    _plugins: Option<FileSwap>,
    _custom_ini: Option<FileSwap>,
    _prefs_ini: Option<FileSwap>,
}

/// Applies `Plugins.txt` and `*Custom.ini` archive invalidation with crash-safe
/// backup/restore before a modded launch. Call before mounting the overlay so
/// non-star games (Oblivion, FNV) compute mtimes against the vanilla game folder.
pub(super) fn prepare_launch(
    target: &Target,
    spec: &BethesdaSpec,
    sources: &[ModPluginSource],
    state: &PluginListState,
) -> Result<BethesdaLaunchGuard, String> {
    let entries = resolve_plugins(spec, sources, state);
    let mut plugins_swap = None;
    if !entries.is_empty()
        && let Some(file) = resolve_plugins_file(target, spec)
    {
        FileSwap::recover(&file)?;
        let original = fs::read(&file).ok();
        let content = render_plugins_txt(spec, &entries, original.as_deref().unwrap_or_default());
        plugins_swap = Some(FileSwap::replace(&file, original.as_deref(), &content)?);
        if !spec.star_format {
            order_by_mtime(&target.install, spec, sources, &entries);
        }
    }

    let mut custom_swap = None;
    if let Some((folder, ini_name)) = spec.custom_ini
        && let Some(docs) = resolve_documents_dir(target, folder)
    {
        let file = activation::join_ci(&docs, &format!("My Games/{folder}/{ini_name}"));
        FileSwap::recover(&file)?;
        let original = fs::read(&file).ok();
        let text = original
            .as_deref()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        if let Some(updated) = ensure_archive_invalidation_ini(&text) {
            custom_swap = Some(FileSwap::replace(
                &file,
                original.as_deref(),
                updated.as_bytes(),
            )?);
        }
    }

    let mut prefs_swap = None;
    if let Some(prefs_rel) = spec.prefs_ini
        && let Some(folder) = prefs_rel.split('/').next()
        && let Some(docs) = resolve_documents_dir(target, folder)
    {
        let file = activation::join_ci(&docs, &format!("My Games/{prefs_rel}"));
        FileSwap::recover(&file)?;
        if let Ok(original) = fs::read(&file) {
            let text = String::from_utf8_lossy(&original);
            if let Some(updated) =
                ensure_ini_section_keys(&text, "Launcher", &[("bEnableFileSelection", "1")])
            {
                prefs_swap = Some(FileSwap::replace(
                    &file,
                    Some(&original),
                    updated.as_bytes(),
                )?);
            }
        }
    }

    Ok(BethesdaLaunchGuard {
        _plugins: plugins_swap,
        _custom_ini: custom_swap,
        _prefs_ini: prefs_swap,
    })
}

/// Recovers any crash-leftover `.raesir-backup` / `.raesir-new` files for a
/// Bethesda game (called before vanilla Play or during startup recovery).
pub(super) fn recover_target(target: &Target) -> Result<(), String> {
    let Some(spec) = bethesda_spec(target.rule.game_id) else {
        return Ok(());
    };
    if let Some(file) = resolve_plugins_file(target, &spec) {
        FileSwap::recover(&file)?;
    }
    if let Some((folder, ini_name)) = spec.custom_ini
        && let Some(docs) = resolve_documents_dir(target, folder)
    {
        let file = activation::join_ci(&docs, &format!("My Games/{folder}/{ini_name}"));
        FileSwap::recover(&file)?;
    }
    if let Some(prefs_rel) = spec.prefs_ini
        && let Some(folder) = prefs_rel.split('/').next()
        && let Some(docs) = resolve_documents_dir(target, folder)
    {
        let file = activation::join_ci(&docs, &format!("My Games/{prefs_rel}"));
        FileSwap::recover(&file)?;
    }
    Ok(())
}

fn order_by_mtime(
    game_dir: &Path,
    spec: &BethesdaSpec,
    sources: &[ModPluginSource],
    entries: &[PluginEntry],
) {
    let vanilla_data = activation::join_ci(game_dir, spec.data_dir);
    let newest_own = fs::read_dir(&vanilla_data)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_file())
                && is_plugin_file(&e.file_name().to_string_lossy())
        })
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
        .unwrap_or_else(|| SystemTime::now() - Duration::from_secs(86_400));

    let mut step = 0u64;
    for entry in entries.iter().filter(|e| e.enabled) {
        step += 1;
        let Some(src) = sources
            .iter()
            .rev()
            .find(|s| s.plugin_name.eq_ignore_ascii_case(&entry.name))
        else {
            continue;
        };
        let base = src.layer_dir.as_deref().unwrap_or(game_dir);
        let plugin_path = activation::join_ci(base, &format!("{}/{}", spec.data_dir, entry.name));
        let target_time = newest_own + Duration::from_secs(step);
        let _ = fs::File::options()
            .write(true)
            .open(&plugin_path)
            .and_then(|f| f.set_modified(target_time));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, mod_id: &str) -> ModPluginSource {
        ModPluginSource {
            plugin_name: name.into(),
            mod_id: mod_id.into(),
            mod_name: mod_id.into(),
            layer_dir: None,
        }
    }

    #[test]
    fn file_swap_restores_original_and_recovers_after_crash() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Plugins.txt");
        fs::write(&file, "*User.esp\r\n").unwrap();

        let swap = FileSwap::replace(&file, Some(b"*User.esp\r\n"), b"*Mod.esp\r\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "*Mod.esp\r\n");
        drop(swap);
        assert_eq!(fs::read_to_string(&file).unwrap(), "*User.esp\r\n");
        assert!(!sibling(&file, BACKUP_SUFFIX).exists());

        // Simulated crash with existing file.
        std::mem::forget(
            FileSwap::replace(&file, Some(b"*User.esp\r\n"), b"*Crashed.esp\r\n").unwrap(),
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "*Crashed.esp\r\n");
        FileSwap::recover(&file).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "*User.esp\r\n");

        // Simulated crash with newly created file.
        fs::remove_file(&file).unwrap();
        std::mem::forget(FileSwap::replace(&file, None, b"*New.esp\r\n").unwrap());
        assert!(file.exists());
        FileSwap::recover(&file).unwrap();
        assert!(!file.exists());
        assert!(!sibling(&file, NEW_SUFFIX).exists());
    }

    #[test]
    fn resolves_masters_first_respects_custom_order_and_renders_star_and_plain_formats() {
        let skyrim = bethesda_spec("skyrim-se").unwrap();
        let sources = vec![
            source("Skyrim.esm", "a"),
            source("A.esp", "a"),
            source("Master.esm", "b"),
            source("B.esp", "b"),
            source("Light.esl", "c"),
        ];
        let mut state = PluginListState {
            order: vec!["B.esp".into(), "A.esp".into()],
            disabled: BTreeSet::new(),
        };
        state.set_enabled("light.ESL", false);

        let entries = resolve_plugins(&skyrim, &sources, &state);
        let names: Vec<(&str, bool)> = entries
            .iter()
            .map(|e| (e.name.as_str(), e.enabled))
            .collect();
        assert_eq!(
            names,
            [
                ("Master.esm", true),
                ("Light.esl", false),
                ("B.esp", true),
                ("A.esp", true),
            ]
        );

        let rendered = String::from_utf8(render_plugins_txt(
            &skyrim,
            &entries,
            b"*Update.esm\r\n*ForeignCC.esl\r\n*A.esp\r\n",
        ))
        .unwrap();
        assert_eq!(
            rendered,
            format!("{PLUGINS_HEADER}\r\n*ForeignCC.esl\r\n*Master.esm\r\nLight.esl\r\n*B.esp\r\n*A.esp\r\n")
        );

        let oblivion = bethesda_spec("oblivion").unwrap();
        let plain = String::from_utf8(render_plugins_txt(&oblivion, &entries, b"")).unwrap();
        assert_eq!(
            plain,
            format!("{PLUGINS_HEADER}\r\nMaster.esm\r\nB.esp\r\nA.esp\r\n")
        );
    }

    #[test]
    fn archive_invalidation_updates_custom_ini_without_clobbering_other_sections() {
        assert_eq!(
            ensure_archive_invalidation_ini("").unwrap(),
            "[Archive]\r\nbInvalidateOlderFiles=1\r\nsResourceDataDirsFinal=\r\n"
        );
        assert_eq!(
            ensure_archive_invalidation_ini("[Display]\niSize=1\n").unwrap(),
            "[Display]\niSize=1\n\n[Archive]\nbInvalidateOlderFiles=1\nsResourceDataDirsFinal=\n"
        );
        assert_eq!(
            ensure_archive_invalidation_ini(
                "[Archive]\r\nbInvalidateOlderFiles=0\r\n\r\n[General]\r\nsLang=EN\r\n"
            )
            .unwrap(),
            "[Archive]\r\nbInvalidateOlderFiles=1\r\nsResourceDataDirsFinal=\r\n\r\n[General]\r\nsLang=EN\r\n"
        );
        assert_eq!(
            ensure_archive_invalidation_ini(
                "[Archive]\nbInvalidateOlderFiles=1\nsResourceDataDirsFinal=\n"
            ),
            None
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn prepare_launch_writes_and_restores_plugins_and_custom_ini_with_crash_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("steamapps");
        let game_dir = apps.join("common/Fallout 4");
        fs::create_dir_all(game_dir.join("Data")).unwrap();
        let user = apps.join("compatdata/377160/pfx/drive_c/users/steamuser");
        let appdata = user.join("AppData/Local/Fallout4");
        let my_games = user.join("Documents/My Games/Fallout4");
        fs::create_dir_all(&appdata).unwrap();
        fs::create_dir_all(&my_games).unwrap();
        let plugins_file = appdata.join("Plugins.txt");
        let custom_ini = my_games.join("Fallout4Custom.ini");
        fs::write(&plugins_file, "*Existing.esp\r\n").unwrap();
        fs::write(&custom_ini, "[General]\r\nsLang=EN\r\n").unwrap();

        let fo4 = crate::catalog::entry(
            "steam",
            "377160",
            "Fallout 4",
            vec![crate::model::Installation {
                library: dir.path().to_string_lossy().into_owned(),
                path: game_dir.to_string_lossy().into_owned(),
                os: crate::model::Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "fixture",
        );
        let target = Target::resolve(&fo4).unwrap();
        let spec = bethesda_spec("fallout4").unwrap();
        let sources = vec![source("MyMod.esp", "m1")];
        let state = PluginListState::default();

        let guard = prepare_launch(&target, &spec, &sources, &state).unwrap();
        assert!(fs::read_to_string(&plugins_file).unwrap().contains("*MyMod.esp"));
        assert!(fs::read_to_string(&custom_ini)
            .unwrap()
            .contains("bInvalidateOlderFiles=1"));
        drop(guard);
        assert_eq!(fs::read_to_string(&plugins_file).unwrap(), "*Existing.esp\r\n");
        assert_eq!(
            fs::read_to_string(&custom_ini).unwrap(),
            "[General]\r\nsLang=EN\r\n"
        );

        // Simulated crash leaves files modified; recover_target restores both cleanly.
        let leaked = prepare_launch(&target, &spec, &sources, &state).unwrap();
        std::mem::forget(leaked);
        assert!(fs::read_to_string(&plugins_file).unwrap().contains("*MyMod.esp"));
        recover_target(&target).unwrap();
        assert_eq!(fs::read_to_string(&plugins_file).unwrap(), "*Existing.esp\r\n");
        assert_eq!(
            fs::read_to_string(&custom_ini).unwrap(),
            "[General]\r\nsLang=EN\r\n"
        );
    }
}
