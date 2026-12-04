//! Turn files that Raesir placed into a game into mods the game actually loads.
//!
//! Copying a Bethesda plugin into `Data/` or a Baldur's Gate 3 `.pak` into
//! `Mods/` is not enough: the game reads a load list from the user's profile
//! inside the Wine prefix. This module keeps those lists in step with Raesir's
//! install receipts. It only adds entries for files Raesir installed and only
//! removes entries it added itself, so a user's own load order is preserved.
use super::modde::Target;
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};

const STATE_FILE: &str = "activation.json";

#[derive(Default, Deserialize, Serialize)]
struct State {
    /// Plugin file names this game's load list received from Raesir.
    #[serde(default)]
    plugins: BTreeSet<String>,
    /// Fallout 76 archive names added to `sResourceArchive2List`.
    #[serde(default)]
    archives: BTreeSet<String>,
    /// Baldur's Gate 3 modules by lowercase `.pak` file name.
    #[serde(default)]
    modules: BTreeMap<String, Module>,
    /// Why the last activation could not finish, shown on the mods page.
    #[serde(default)]
    issue: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct Module {
    pub(super) folder: String,
    pub(super) name: String,
    pub(super) uuid: String,
    pub(super) version64: String,
    pub(super) md5: String,
    pub(super) publish_handle: String,
}

/// Find the Wine prefix a game runs in. Steam keeps it next to the library;
/// Heroic records it per game.
pub(super) fn prefix(game: &LibraryGame, install: &Path) -> Option<PathBuf> {
    match game.store.as_str() {
        "steam" => {
            let common = install.parent()?;
            let apps = common.parent()?;
            (common.file_name()? == "common" && apps.file_name()? == "steamapps")
                .then(|| apps.join("compatdata").join(&game.id).join("pfx"))
                .filter(|p| p.join("drive_c").is_dir())
        }
        "epic" | "epic_v2" | "gog" => {
            let home = crate::platform::home()?;
            [
                home.join(".config/heroic/GamesConfig"),
                home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/GamesConfig"),
            ]
            .into_iter()
            .find_map(|dir| {
                let value = crate::discovery::json(&dir.join(format!("{}.json", game.id))).ok()?;
                let raw = value.get(&game.id)?.get("winePrefix")?.as_str()?;
                let path = PathBuf::from(raw);
                [path.join("pfx"), path]
                    .into_iter()
                    .find(|p| p.join("drive_c").is_dir())
            })
        }
        _ => None,
    }
}

/// The Windows user profile Proton or Wine created inside a prefix.
fn user_dir(prefix: &Path) -> Option<PathBuf> {
    let users = prefix.join("drive_c/users");
    let steam = users.join("steamuser");
    if steam.is_dir() {
        return Some(steam);
    }
    let mut found = fs::read_dir(&users)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != "Public"));
    let only = found.next()?;
    found.next().is_none().then_some(only)
}

/// Locate a child by name, ignoring case, as the Windows game would.
fn child_ci(dir: &Path, name: &str) -> PathBuf {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .unwrap_or_else(|| dir.join(name))
}

pub(super) fn join_ci(base: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .filter(|part| !part.is_empty())
        .fold(base.to_owned(), |dir, part| child_ci(&dir, part))
}

#[derive(Clone, Copy)]
enum ListFormat {
    /// `*Name.esp` marks an enabled plugin (Skyrim SE, Fallout 4, Starfield).
    Starred,
    /// Every listed plugin is enabled (Oblivion, Fallout: New Vegas).
    Listed,
}

enum ListLocation {
    /// `AppData/Local/<folder>` in the prefix.
    Prefix(&'static str),
    /// A path inside the installation.
    Install(&'static str),
}

struct PluginRules {
    list: ListLocation,
    format: ListFormat,
    /// Folder holding plugins, relative to the installation.
    data: &'static str,
}

fn plugin_rules(target: &Target) -> Option<PluginRules> {
    let (list, format, data) = match target.rule.game_id {
        "skyrim-se" | "skyrim-ae" => (
            ListLocation::Prefix(match target.store.as_str() {
                "gog" => "Skyrim Special Edition GOG",
                "epic" | "epic_v2" => "Skyrim Special Edition EPIC",
                _ => "Skyrim Special Edition",
            }),
            ListFormat::Starred,
            "Data",
        ),
        "fallout4" => (
            ListLocation::Prefix("Fallout4"),
            ListFormat::Starred,
            "Data",
        ),
        "starfield" => (
            ListLocation::Prefix("Starfield"),
            ListFormat::Starred,
            "Data",
        ),
        "fallout-new-vegas" => (
            ListLocation::Prefix("FalloutNV"),
            ListFormat::Listed,
            "Data",
        ),
        "oblivion" => (ListLocation::Prefix("Oblivion"), ListFormat::Listed, "Data"),
        "oblivion-remastered" => (
            ListLocation::Install("OblivionRemastered/Content/Dev/ObvData/Data/Plugins.txt"),
            ListFormat::Listed,
            "OblivionRemastered/Content/Dev/ObvData/Data",
        ),
        _ => return None,
    };
    Some(PluginRules { list, format, data })
}

/// INI values a Creation Engine game needs before it reads loose mod files.
struct IniRule {
    /// Relative to `Documents/My Games`.
    file: &'static str,
    section: &'static str,
    key: &'static str,
    value: &'static str,
    /// Replace an existing different value. Otherwise only fill in a missing key.
    force: bool,
    /// Only edit a file the game already created.
    existing_only: bool,
}

const fn ini(
    file: &'static str,
    section: &'static str,
    key: &'static str,
    value: &'static str,
) -> IniRule {
    IniRule {
        file,
        section,
        key,
        value,
        force: false,
        existing_only: false,
    }
}

fn ini_rules(game_id: &str) -> &'static [IniRule] {
    const FALLOUT4: &[IniRule] = &[
        ini(
            "Fallout4/Fallout4Custom.ini",
            "Archive",
            "bInvalidateOlderFiles",
            "1",
        ),
        ini(
            "Fallout4/Fallout4Custom.ini",
            "Archive",
            "sResourceDataDirsFinal",
            "",
        ),
        // Without this, Fallout 4 ignores plugins.txt.
        IniRule {
            file: "Fallout4/Fallout4Prefs.ini",
            section: "Launcher",
            key: "bEnableFileSelection",
            value: "1",
            force: true,
            existing_only: true,
        },
    ];
    const STARFIELD: &[IniRule] = &[
        ini(
            "Starfield/StarfieldCustom.ini",
            "Archive",
            "bInvalidateOlderFiles",
            "1",
        ),
        ini(
            "Starfield/StarfieldCustom.ini",
            "Archive",
            "sResourceDataDirsFinal",
            "",
        ),
    ];
    const FALLOUT76: &[IniRule] = &[
        ini(
            "Fallout 76/Fallout76Custom.ini",
            "Archive",
            "bInvalidateOlderFiles",
            "1",
        ),
        ini(
            "Fallout 76/Fallout76Custom.ini",
            "Archive",
            "sResourceDataDirsFinal",
            "",
        ),
    ];
    match game_id {
        "fallout4" => FALLOUT4,
        "starfield" => STARFIELD,
        "fallout76" => FALLOUT76,
        _ => &[],
    }
}

/// Whether this game has a load list or settings that Raesir maintains.
pub(super) fn manages(target: &Target) -> bool {
    plugin_rules(target).is_some()
        || !ini_rules(target.rule.game_id).is_empty()
        || target.rule.game_id == "baldurs-gate3"
}

/// Kept beside, not inside, the receipt folder: every JSON file there is a receipt.
fn state_path(target: &Target, manager: &Manager) -> PathBuf {
    let receipts = target.receipt_dir(manager);
    let name = receipts
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    receipts.with_file_name(format!("{name}.{STATE_FILE}"))
}

fn read_state(path: &Path) -> State {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Bring the game's load lists in line with the installed receipts. Failures are
/// recorded for the mods page instead of undoing an install that succeeded.
pub(super) fn refresh(target: &Target, manager: &Manager) {
    if !manages(target) {
        return;
    }
    let path = state_path(target, manager);
    let mut state = read_state(&path);
    state.issue = sync(target, manager, &mut state).err();
    if let Err(error) = crate::storage::write_json(&path, &state) {
        eprintln!("Could not save mod activation state: {error}");
    }
}

/// Problems from the last activation, for the mods page.
pub(super) fn warnings(target: &Target, manager: &Manager) -> Vec<String> {
    read_state(&state_path(target, manager))
        .issue
        .map(|issue| format!("Mod activation: {issue}"))
        .into_iter()
        .collect()
}

fn sync(target: &Target, manager: &Manager, state: &mut State) -> Result<(), String> {
    let files = target.installed_files(manager)?;
    let mut issues = Vec::new();
    if let Some(rules) = plugin_rules(target) {
        if let Err(error) = sync_plugins(target, &rules, &files, state) {
            issues.push(error);
        }
    }
    if !files.is_empty() {
        for rule in ini_rules(target.rule.game_id) {
            if let Err(error) = apply_ini(target, rule) {
                issues.push(error);
            }
        }
    }
    if target.rule.game_id == "fallout76"
        && let Err(error) = sync_fallout76_archives(target, &files, state)
    {
        issues.push(error);
    }
    if target.rule.game_id == "baldurs-gate3"
        && let Err(error) = sync_bg3(target, &files, state)
    {
        issues.push(error);
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join(" "))
    }
}

fn files_in(files: &[PathBuf], dir: &str, extensions: &[&str]) -> Vec<String> {
    let dir = Path::new(dir);
    let mut names: Vec<String> = files
        .iter()
        .filter(|file| {
            file.parent().is_some_and(|parent| {
                parent.components().count() == dir.components().count()
                    && parent
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&dir.to_string_lossy())
            })
        })
        .filter(|file| {
            file.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
        })
        .filter_map(|file| file.file_name()?.to_str().map(str::to_owned))
        .collect();
    // Masters load before ordinary plugins.
    names.sort_by_key(|name| {
        let lower = name.to_lowercase();
        (!(lower.ends_with(".esm") || lower.ends_with(".esl")), lower)
    });
    names
}

fn documents(target: &Target) -> Result<PathBuf, String> {
    let prefix = target
        .prefix
        .as_deref()
        .ok_or("Start the game once so its Proton profile exists, then reopen this page.")?;
    let user = user_dir(prefix).ok_or("Start the game once so its Proton profile exists.")?;
    Ok(child_ci(&user, "Documents"))
}

fn plugin_list_path(target: &Target, rules: &PluginRules) -> Result<PathBuf, String> {
    match rules.list {
        ListLocation::Install(relative) => Ok(join_ci(&target.install, relative)),
        ListLocation::Prefix(folder) => {
            let prefix = target.prefix.as_deref().ok_or(
                "Start the game once so Proton creates its profile. Raesir then enables the installed plugins.",
            )?;
            let user = user_dir(prefix)
                .ok_or("Start the game once so Proton creates its user profile.")?;
            let dir = join_ci(&user, &format!("AppData/Local/{folder}"));
            Ok(child_ci(&dir, "Plugins.txt"))
        }
    }
}

fn sync_plugins(
    target: &Target,
    rules: &PluginRules,
    files: &[PathBuf],
    state: &mut State,
) -> Result<(), String> {
    let wanted = files_in(files, rules.data, &["esp", "esm", "esl"]);
    let lower: BTreeSet<String> = wanted.iter().map(|n| n.to_lowercase()).collect();
    let stale: BTreeSet<String> = state
        .plugins
        .iter()
        .filter(|name| !lower.contains(*name))
        .cloned()
        .collect();
    if wanted.is_empty() && stale.is_empty() {
        return Ok(());
    }
    let path = plugin_list_path(target, rules)?;
    let original = match fs::read(&path) {
        Ok(bytes) => Some(decode_text(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    let text = original.clone().unwrap_or_default();
    let updated = edit_plugin_list(&text, rules.format, &wanted, &stale);
    if original.as_deref() != Some(updated.as_str()) {
        write_preserving(&path, updated.as_bytes())?;
    }
    state.plugins = lower;
    Ok(())
}

fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| bytes.iter().map(|&b| b as char).collect())
}

fn plugin_name(line: &str) -> &str {
    line.trim().trim_start_matches('*').trim()
}

/// Add Raesir's plugins and drop ones it removed, keeping every other line.
fn edit_plugin_list(
    text: &str,
    format: ListFormat,
    wanted: &[String],
    stale: &BTreeSet<String>,
) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| {
            let name = plugin_name(line);
            line.trim_start().starts_with('#')
                || name.is_empty()
                || !stale.contains(&name.to_lowercase())
        })
        .map(str::to_owned)
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let present: BTreeSet<String> = lines
        .iter()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| plugin_name(line).to_lowercase())
        .collect();
    for name in wanted {
        if !present.contains(&name.to_lowercase()) {
            lines.push(match format {
                ListFormat::Starred => format!("*{name}"),
                ListFormat::Listed => name.clone(),
            });
        }
    }
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join(newline);
    out.push_str(newline);
    out
}

/// Write through a temporary file, keeping the old file's permissions so a
/// list the user made read-only stays read-only.
fn write_preserving(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid settings path")?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    let permissions = fs::metadata(path).ok().map(|m| m.permissions());
    let temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    fs::write(temp.path(), contents).map_err(|e| e.to_string())?;
    if let Some(permissions) = permissions {
        fs::set_permissions(temp.path(), permissions).map_err(|e| e.to_string())?;
    }
    temp.persist(path)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(())
}

fn apply_ini(target: &Target, rule: &IniRule) -> Result<(), String> {
    let path = join_ci(&documents(target)?, &format!("My Games/{}", rule.file));
    let original = match fs::read(&path) {
        Ok(bytes) => Some(decode_text(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if rule.existing_only {
                return Err(format!(
                    "Start the game once so it creates {}.",
                    Path::new(rule.file)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                ));
            }
            None
        }
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    let text = original.clone().unwrap_or_default();
    let updated = set_ini(&text, rule.section, rule.key, |current| match current {
        Some(value) if !rule.force || value == rule.value => None,
        _ => Some(rule.value.to_owned()),
    });
    if let Some(updated) = updated
        && original.as_deref() != Some(updated.as_str())
    {
        write_preserving(&path, updated.as_bytes())?;
    }
    Ok(())
}

/// Edit one INI key. `decide` receives the current value and returns the new
/// one, or `None` to leave the file unchanged.
fn set_ini(
    text: &str,
    section: &str,
    key: &str,
    decide: impl FnOnce(Option<&str>) -> Option<String>,
) -> Option<String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let header = |line: &str| {
        let line = line.trim();
        (line.starts_with('[') && line.ends_with(']'))
            .then(|| line[1..line.len() - 1].trim().to_owned())
    };
    let start = lines
        .iter()
        .position(|line| header(line).is_some_and(|name| name.eq_ignore_ascii_case(section)));
    let mut existing = None;
    if let Some(start) = start {
        for (index, line) in lines.iter().enumerate().skip(start + 1) {
            if header(line).is_some() {
                break;
            }
            if let Some((name, value)) = line.split_once('=')
                && name.trim().eq_ignore_ascii_case(key)
            {
                existing = Some((index, value.trim().to_owned()));
                break;
            }
        }
    }
    let value = decide(existing.as_ref().map(|(_, v)| v.as_str()))?;
    let entry = format!("{key}={value}");
    match (existing, start) {
        (Some((index, _)), _) => lines[index] = entry,
        (None, Some(start)) => {
            let mut end = start + 1;
            while end < lines.len() && header(&lines[end]).is_none() {
                end += 1;
            }
            while end > start + 1 && lines[end - 1].trim().is_empty() {
                end -= 1;
            }
            lines.insert(end, entry);
        }
        (None, None) => {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("[{section}]"));
            lines.push(entry);
        }
    }
    let mut out = lines.join(newline);
    out.push_str(newline);
    Some(out)
}

fn sync_fallout76_archives(
    target: &Target,
    files: &[PathBuf],
    state: &mut State,
) -> Result<(), String> {
    let wanted = files_in(files, "Data", &["ba2"]);
    let lower: BTreeSet<String> = wanted.iter().map(|n| n.to_lowercase()).collect();
    if wanted.is_empty() && state.archives.is_empty() {
        return Ok(());
    }
    let path = join_ci(
        &documents(target)?,
        "My Games/Fallout 76/Fallout76Custom.ini",
    );
    let original = match fs::read(&path) {
        Ok(bytes) => Some(decode_text(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    let text = original.clone().unwrap_or_default();
    let stale = state.archives.clone();
    let updated = set_ini(&text, "Archive", "sResourceArchive2List", |current| {
        let mut names: Vec<String> = current
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .filter(|name| {
                let name = name.to_lowercase();
                lower.contains(&name) || !stale.contains(&name)
            })
            .map(str::to_owned)
            .collect();
        for name in &wanted {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                names.push(name.clone());
            }
        }
        let value = names.join(", ");
        (current != Some(value.as_str())).then_some(value)
    });
    if let Some(updated) = updated
        && original.as_deref() != Some(updated.as_str())
    {
        write_preserving(&path, updated.as_bytes())?;
    }
    state.archives = lower;
    Ok(())
}

// ---------------------------------------------------------------------------
// Baldur's Gate 3

/// The base game module that a fresh `modsettings.lsx` must list first.
const BG3_BASE: [(&str, &str, &str); 6] = [
    ("Folder", "LSString", "GustavX"),
    ("MD5", "LSString", ""),
    ("Name", "LSString", "GustavX"),
    ("PublishHandle", "uint64", "0"),
    ("UUID", "guid", "cb555efe-2d9e-131f-8195-a89329d218ea"),
    ("Version64", "int64", "36028797018963968"),
];

type Attributes = Vec<(String, String, String)>;

fn module_attributes(module: &Module) -> Attributes {
    [
        ("Folder", "LSString", module.folder.as_str()),
        ("MD5", "LSString", module.md5.as_str()),
        ("Name", "LSString", module.name.as_str()),
        ("PublishHandle", "uint64", module.publish_handle.as_str()),
        ("UUID", "guid", module.uuid.as_str()),
        ("Version64", "int64", module.version64.as_str()),
    ]
    .into_iter()
    .map(|(id, ty, value)| (id.to_owned(), ty.to_owned(), value.to_owned()))
    .collect()
}

fn attribute<'a>(attributes: &'a Attributes, id: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _, _)| name == id)
        .map(|(_, _, value)| value.as_str())
}

fn sync_bg3(target: &Target, files: &[PathBuf], state: &mut State) -> Result<(), String> {
    let mods = target.mod_root.to_string_lossy().into_owned();
    let paks = files_in(files, &mods, &["pak"]);
    let mut current = BTreeMap::new();
    let mut unreadable = Vec::new();
    for name in &paks {
        let key = name.to_lowercase();
        // Re-read installed packages: an update keeps the file name but may
        // change the version. The saved copy covers files that were removed.
        match bg3_module(&target.root.join(&target.mod_root).join(name)) {
            Ok(module) => {
                current.insert(key, module);
            }
            Err(error) => match state.modules.get(&key) {
                Some(module) => {
                    current.insert(key, module.clone());
                }
                None => unreadable.push(format!("{name}: {error}")),
            },
        }
    }
    let installed: BTreeSet<String> = current.values().map(|m| m.uuid.to_lowercase()).collect();
    let removed: BTreeSet<String> = state
        .modules
        .values()
        .map(|module| module.uuid.to_lowercase())
        .filter(|uuid| !installed.contains(uuid))
        .collect();
    if current.is_empty() && removed.is_empty() && unreadable.is_empty() {
        return Ok(());
    }
    let path = join_ci(&target.root, "PlayerProfiles/Public/modsettings.lsx");
    let original = match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Could not read modsettings.lsx: {e}")),
    };
    let updated = edit_modsettings(original.as_deref(), current.values(), &removed)?;
    if original.as_deref() != Some(updated.as_str()) {
        write_preserving(&path, updated.as_bytes())?;
    }
    state.modules = current;
    if unreadable.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Could not read the module details of {}. Enable it in the game's mod manager.",
            unreadable.join("; ")
        ))
    }
}

fn edit_modsettings<'a>(
    original: Option<&str>,
    add: impl Iterator<Item = &'a Module>,
    remove: &BTreeSet<String>,
) -> Result<String, String> {
    let mut version = None;
    let mut entries: Vec<Attributes> = Vec::new();
    let mut had_order = false;
    if let Some(text) = original {
        let doc = roxmltree::Document::parse(text.trim_start_matches('\u{feff}')).map_err(|e| {
            format!("modsettings.lsx is not valid XML ({e}); it was left unchanged")
        })?;
        version = doc
            .descendants()
            .find(|n| n.has_tag_name("version"))
            .map(|n| {
                n.attributes()
                    .map(|a| (a.name().to_owned(), a.value().to_owned()))
                    .collect::<Vec<_>>()
            });
        had_order = doc
            .descendants()
            .any(|n| n.has_tag_name("node") && n.attribute("id") == Some("ModOrder"));
        let mods = doc
            .descendants()
            .find(|n| n.has_tag_name("node") && n.attribute("id") == Some("Mods"));
        for node in mods
            .into_iter()
            .flat_map(|n| n.descendants())
            .filter(|n| n.has_tag_name("node") && n.attribute("id") == Some("ModuleShortDesc"))
        {
            entries.push(
                node.children()
                    .filter(|c| c.has_tag_name("attribute"))
                    .map(|c| {
                        (
                            c.attribute("id").unwrap_or_default().to_owned(),
                            c.attribute("type").unwrap_or_default().to_owned(),
                            c.attribute("value").unwrap_or_default().to_owned(),
                        )
                    })
                    .collect(),
            );
        }
    }
    if entries.is_empty() {
        entries.push(
            BG3_BASE
                .iter()
                .map(|(id, ty, value)| ((*id).to_owned(), (*ty).to_owned(), (*value).to_owned()))
                .collect(),
        );
    }
    entries.retain(|entry| {
        !attribute(entry, "UUID").is_some_and(|uuid| remove.contains(&uuid.to_lowercase()))
    });
    for module in add {
        let fresh = module_attributes(module);
        match entries.iter_mut().find(|entry| {
            attribute(entry, "UUID").is_some_and(|uuid| uuid.eq_ignore_ascii_case(&module.uuid))
        }) {
            // Raesir installed this module, so keep its entry current after updates.
            Some(entry) => *entry = fresh,
            None => entries.push(fresh),
        }
    }
    let version = version.unwrap_or_else(|| {
        [
            ("major", "4"),
            ("minor", "8"),
            ("revision", "0"),
            ("build", "10"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
    });
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<save>\n  <version");
    for (name, value) in &version {
        out.push_str(&format!(" {name}=\"{}\"", xml_escape(value)));
    }
    out.push_str(
        "/>\n  <region id=\"ModuleSettings\">\n    <node id=\"root\">\n      <children>\n",
    );
    if had_order {
        out.push_str("        <node id=\"ModOrder\">\n          <children>\n");
        for uuid in entries.iter().filter_map(|e| attribute(e, "UUID")) {
            out.push_str(&format!(
                "            <node id=\"Module\">\n              <attribute id=\"UUID\" type=\"FixedString\" value=\"{}\"/>\n            </node>\n",
                xml_escape(uuid)
            ));
        }
        out.push_str("          </children>\n        </node>\n");
    }
    out.push_str("        <node id=\"Mods\">\n          <children>\n");
    for entry in &entries {
        out.push_str("            <node id=\"ModuleShortDesc\">\n");
        for (id, ty, value) in entry {
            out.push_str(&format!(
                "              <attribute id=\"{}\" type=\"{}\" value=\"{}\"/>\n",
                xml_escape(id),
                xml_escape(ty),
                xml_escape(value)
            ));
        }
        out.push_str("            </node>\n");
    }
    out.push_str("          </children>\n        </node>\n      </children>\n    </node>\n  </region>\n</save>\n");
    Ok(out)
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

const LSPK_ENTRY: usize = 272;

/// Read `Mods/<Folder>/meta.lsx` from a Larian LSPK v18 package.
pub(super) fn bg3_module(pak: &Path) -> Result<Module, String> {
    let mut file = fs::File::open(pak).map_err(|e| e.to_string())?;
    let mut header = [0u8; 40];
    file.read_exact(&mut header)
        .map_err(|_| "not a Larian package".to_owned())?;
    if &header[..4] != b"LSPK" {
        return Err("not a Larian package".into());
    }
    let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let version = u32_at(&header, 4);
    if version != 18 {
        return Err(format!("package version {version} is not supported"));
    }
    let list_offset = u64::from_le_bytes(header[8..16].try_into().unwrap());
    file.seek(SeekFrom::Start(list_offset))
        .map_err(|e| e.to_string())?;
    let mut counts = [0u8; 8];
    file.read_exact(&mut counts).map_err(|e| e.to_string())?;
    let count = u32_at(&counts, 0) as usize;
    let compressed = u32_at(&counts, 4) as usize;
    if count == 0 || count > 200_000 || compressed > 64 << 20 {
        return Err("the package file list is invalid".into());
    }
    let mut list = vec![0; compressed];
    file.read_exact(&mut list).map_err(|e| e.to_string())?;
    let list = lz4_flex::block::decompress(&list, count * LSPK_ENTRY)
        .map_err(|_| "the package file list is damaged".to_owned())?;
    if list.len() != count * LSPK_ENTRY {
        return Err("the package file list is damaged".into());
    }
    let entry = list
        .chunks_exact(LSPK_ENTRY)
        .find(|entry| {
            let end = entry[..256].iter().position(|&b| b == 0).unwrap_or(256);
            let name = String::from_utf8_lossy(&entry[..end]).replace('\\', "/");
            let parts: Vec<&str> = name.split('/').collect();
            parts.len() == 3
                && parts[0].eq_ignore_ascii_case("Mods")
                && parts[2].eq_ignore_ascii_case("meta.lsx")
        })
        .ok_or("the package has no meta.lsx")?;
    let offset = u64::from(u32_at(entry, 256))
        | (u64::from(u16::from_le_bytes([entry[260], entry[261]])) << 32);
    let part = entry[262];
    let flags = entry[263];
    let stored = u32_at(entry, 264) as usize;
    let size = u32_at(entry, 268) as usize;
    if part != 0 || stored > 4 << 20 || size > 16 << 20 {
        return Err("meta.lsx is stored in an unsupported way".into());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut data = vec![0; stored];
    file.read_exact(&mut data).map_err(|e| e.to_string())?;
    let data = match flags & 0x0F {
        0 => data,
        2 => lz4_flex::block::decompress(&data, size)
            .map_err(|_| "meta.lsx is damaged".to_owned())?,
        #[cfg(target_os = "linux")]
        3 => zstd::bulk::decompress(&data, size).map_err(|_| "meta.lsx is damaged".to_owned())?,
        method => return Err(format!("meta.lsx uses unsupported compression {method}")),
    };
    parse_meta(&decode_text(&data))
}

fn parse_meta(text: &str) -> Result<Module, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("meta.lsx is invalid: {e}"))?;
    let info = doc
        .descendants()
        .find(|n| n.has_tag_name("node") && n.attribute("id") == Some("ModuleInfo"))
        .ok_or("meta.lsx has no ModuleInfo")?;
    let value = |id: &str| {
        info.children()
            .filter(|c| c.has_tag_name("attribute"))
            .find(|c| c.attribute("id") == Some(id))
            .and_then(|c| c.attribute("value"))
            .map(str::to_owned)
    };
    let uuid = value("UUID")
        .filter(|u| !u.is_empty())
        .ok_or("meta.lsx has no UUID")?;
    let folder = value("Folder")
        .filter(|f| !f.is_empty())
        .ok_or("meta.lsx has no Folder")?;
    Ok(Module {
        name: value("Name")
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| folder.clone()),
        folder,
        uuid,
        version64: value("Version64")
            .or_else(|| value("Version"))
            .filter(|v| v.parse::<i64>().is_ok())
            .unwrap_or_else(|| "36028797018963968".into()),
        md5: value("MD5").unwrap_or_default(),
        publish_handle: value("PublishHandle")
            .filter(|v| v.parse::<u64>().is_ok())
            .unwrap_or_else(|| "0".into()),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn plugin_list_keeps_user_order_and_only_removes_raesir_entries() {
        let text = "# This file is used by the game\r\n*Unofficial Patch.esp\r\nDisabled.esp\r\n*Old Raesir.esp\r\n";
        let stale = BTreeSet::from(["old raesir.esp".to_owned()]);
        let wanted = vec!["New Master.esm".to_owned(), "Disabled.esp".to_owned()];
        assert_eq!(
            edit_plugin_list(text, ListFormat::Starred, &wanted, &stale),
            "# This file is used by the game\r\n*Unofficial Patch.esp\r\nDisabled.esp\r\n*New Master.esm\r\n"
        );
        assert_eq!(
            edit_plugin_list("", ListFormat::Listed, &["A.esp".into()], &BTreeSet::new()),
            "A.esp\n"
        );
    }

    #[test]
    fn plugin_files_are_taken_from_the_data_folder_with_masters_first() {
        let files = [
            "Data/b.esp",
            "Data/A.ESM",
            "Data/meshes/x.esp",
            "Data/textures/t.dds",
            "skse64_loader.exe",
            "data/c.esl",
        ]
        .map(PathBuf::from);
        assert_eq!(
            files_in(&files, "Data", &["esp", "esm", "esl"]),
            ["A.ESM", "c.esl", "b.esp"]
        );
    }

    #[test]
    fn ini_edits_fill_missing_keys_and_keep_other_content() {
        let text = "[Display]\r\niSize W=1920\r\n\r\n[Launcher]\r\nbEnableFileSelection=0\r\n";
        let forced = set_ini(text, "launcher", "bEnableFileSelection", |v| {
            (v != Some("1")).then(|| "1".into())
        })
        .unwrap();
        assert_eq!(
            forced,
            "[Display]\r\niSize W=1920\r\n\r\n[Launcher]\r\nbEnableFileSelection=1\r\n"
        );
        let added = set_ini("[Display]\nx=1\n\n[General]\ny=2\n", "Display", "z", |_| {
            Some("3".into())
        })
        .unwrap();
        assert_eq!(added, "[Display]\nx=1\nz=3\n\n[General]\ny=2\n");
        let created =
            set_ini("", "Archive", "bInvalidateOlderFiles", |_| Some("1".into())).unwrap();
        assert_eq!(created, "[Archive]\nbInvalidateOlderFiles=1\n");
        assert!(
            set_ini(
                "[Archive]\nbInvalidateOlderFiles=0\n",
                "Archive",
                "bInvalidateOlderFiles",
                |v| { v.is_none().then(|| "1".into()) }
            )
            .is_none()
        );
    }

    pub(in crate::mods) fn module(name: &str, uuid: &str) -> Module {
        Module {
            folder: name.into(),
            name: name.into(),
            uuid: uuid.into(),
            version64: "36028797018963968".into(),
            md5: String::new(),
            publish_handle: "0".into(),
        }
    }

    #[test]
    fn modsettings_keeps_existing_modules_and_starts_new_files_with_the_base_game() {
        let existing = r#"<?xml version="1.0" encoding="UTF-8"?>
<save>
  <version major="4" minor="8" revision="0" build="200"/>
  <region id="ModuleSettings">
    <node id="root">
      <children>
        <node id="Mods">
          <children>
            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSString" value="GustavX"/>
              <attribute id="UUID" type="guid" value="cb555efe-2d9e-131f-8195-a89329d218ea"/>
            </node>
            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSString" value="UserMod"/>
              <attribute id="UUID" type="guid" value="11111111-1111-1111-1111-111111111111"/>
            </node>
            <node id="ModuleShortDesc">
              <attribute id="Folder" type="LSString" value="Gone"/>
              <attribute id="UUID" type="guid" value="22222222-2222-2222-2222-222222222222"/>
            </node>
          </children>
        </node>
      </children>
    </node>
  </region>
</save>"#;
        let added = module("Fancy & <Mod>", "33333333-3333-3333-3333-333333333333");
        let removed = BTreeSet::from(["22222222-2222-2222-2222-222222222222".to_owned()]);
        let out = edit_modsettings(Some(existing), [&added].into_iter(), &removed).unwrap();
        let doc = roxmltree::Document::parse(&out).unwrap();
        let uuids: Vec<_> = doc
            .descendants()
            .filter(|n| n.attribute("id") == Some("UUID"))
            .filter_map(|n| n.attribute("value"))
            .collect();
        assert_eq!(
            uuids,
            [
                "cb555efe-2d9e-131f-8195-a89329d218ea",
                "11111111-1111-1111-1111-111111111111",
                "33333333-3333-3333-3333-333333333333"
            ]
        );
        assert!(out.contains(r#"build="200""#));
        assert!(out.contains("Fancy &amp; &lt;Mod&gt;"));
        assert!(!out.contains("ModOrder"));

        let fresh = edit_modsettings(None, [&added].into_iter(), &BTreeSet::new()).unwrap();
        let doc = roxmltree::Document::parse(&fresh).unwrap();
        let folders: Vec<_> = doc
            .descendants()
            .filter(|n| n.attribute("id") == Some("Folder"))
            .filter_map(|n| n.attribute("value"))
            .collect();
        assert_eq!(folders, ["GustavX", "Fancy & <Mod>"]);
        assert!(edit_modsettings(Some("<save"), std::iter::empty(), &BTreeSet::new()).is_err());
    }

    /// Build a minimal LSPK v18 package holding `Mods/<folder>/meta.lsx`.
    pub(in crate::mods) fn write_pak(path: &Path, folder: &str, uuid: &str, compress: bool) {
        let meta = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<save><region id="Config"><node id="root"><children>
<node id="Dependencies"><children><node id="ModuleShortDesc">
<attribute id="UUID" type="guid" value="dependency-uuid"/></node></children></node>
<node id="ModuleInfo">
<attribute id="Folder" type="LSString" value="{folder}"/>
<attribute id="Name" type="LSString" value="{folder} Name"/>
<attribute id="UUID" type="FixedString" value="{uuid}"/>
<attribute id="Version64" type="int64" value="36028797018963970"/>
</node></children></node></region></save>"#
        );
        let stored = if compress {
            lz4_flex::block::compress(meta.as_bytes())
        } else {
            meta.as_bytes().to_vec()
        };
        let data_offset = 40u64;
        let mut entry = vec![0u8; LSPK_ENTRY];
        let name = format!("Mods/{folder}/meta.lsx");
        entry[..name.len()].copy_from_slice(name.as_bytes());
        entry[256..260].copy_from_slice(&(data_offset as u32).to_le_bytes());
        entry[263] = if compress { 2 } else { 0 };
        entry[264..268].copy_from_slice(&(stored.len() as u32).to_le_bytes());
        entry[268..272]
            .copy_from_slice(&(if compress { meta.len() as u32 } else { 0 }).to_le_bytes());
        let list = lz4_flex::block::compress(&entry);
        let list_offset = data_offset + stored.len() as u64;
        let mut out = Vec::new();
        out.extend_from_slice(b"LSPK");
        out.extend_from_slice(&18u32.to_le_bytes());
        out.extend_from_slice(&list_offset.to_le_bytes());
        out.extend_from_slice(&((8 + list.len()) as u32).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.resize(data_offset as usize, 0);
        out.extend_from_slice(&stored);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        out.extend_from_slice(&list);
        fs::write(path, out).unwrap();
    }

    #[test]
    fn reads_module_info_from_compressed_and_stored_packages() {
        let dir = tempfile::tempdir().unwrap();
        for compress in [true, false] {
            let pak = dir.path().join(format!("{compress}.pak"));
            write_pak(
                &pak,
                "Fixture",
                "44444444-4444-4444-4444-444444444444",
                compress,
            );
            let module = bg3_module(&pak).unwrap();
            assert_eq!(module.folder, "Fixture");
            assert_eq!(module.name, "Fixture Name");
            assert_eq!(module.uuid, "44444444-4444-4444-4444-444444444444");
            assert_eq!(module.version64, "36028797018963970");
        }
        let junk = dir.path().join("junk.pak");
        fs::write(
            &junk,
            b"not a package at all, but long enough to have a header",
        )
        .unwrap();
        assert!(bg3_module(&junk).is_err());
    }
}
