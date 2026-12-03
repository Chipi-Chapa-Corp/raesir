//! Install options for mods that ship a FOMOD or BAIN installer.
//!
//! `fomod-oxide` evaluates the installer, while Raesir places the files itself:
//! FOMOD paths use Windows separators and casing that do not match the
//! extracted archive on Linux. Choices are stored with the install receipt so
//! updates can reuse them.
use super::*;
use super::{activation, modde::Target};
use fomod_oxide::{
    EvalContext, Evaluate, FileState, Installer, ModuleConfig,
    condition::CompositeDependency,
    config::{FileItem, GroupType, PluginType},
};
use modde_core::installer::{self, InstallMethod};
use std::collections::BTreeMap;

const PENDING: &str = "\u{1}install-options:";
/// Internal marker for a FOMOD or BAIN archive that needs the user's choices.
pub(super) const ASK: &str = "\u{1}install-options";
pub(super) const CHANGED: &str =
    "This mod's install options changed. Reinstall it to choose them again.";

/// The install-options session named by an install error, if the archive is
/// waiting for the user's choices.
pub fn pending(error: &str) -> Option<&str> {
    error.strip_prefix(PENDING)
}

/// Step name → group name → chosen option names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Choices(BTreeMap<String, BTreeMap<String, Vec<String>>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    One,
    AtMostOne,
    AtLeastOne,
    All,
    Any,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usability {
    Required,
    Recommended,
    Optional,
    CouldBeUsable,
    NotUsable,
}

#[derive(Clone, Debug)]
pub struct Choice {
    pub name: String,
    pub description: String,
    pub image: Option<PathBuf>,
    pub usability: Usability,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub pick: Pick,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub name: String,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug)]
struct Operation {
    source: String,
    destination: String,
    folder: bool,
    priority: i32,
}

#[derive(Clone)]
enum Kind {
    Fomod {
        config: Box<ModuleConfig>,
        context: Box<EvalContext>,
    },
    Bain {
        packages: Vec<String>,
    },
}

#[derive(Clone)]
pub struct Wizard {
    pub title: String,
    pub image: Option<PathBuf>,
    root: PathBuf,
    kind: Kind,
    choices: Choices,
    steps: Vec<Step>,
    operations: Vec<Operation>,
}

/// Windows-style archive path to a relative `/` path. `None` for paths that
/// leave the archive.
fn clean(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.trim().split(['\\', '/']) {
        match part {
            "" | "." => {}
            ".." => return None,
            part if part.contains(':') => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// FOMOD files are often UTF-16 or Windows-1252.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], big: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| {
                if big {
                    u16::from_be_bytes([c[0], c[1]])
                } else {
                    u16::from_le_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, false),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, true),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [first, 0, ..] if *first != 0 => utf16(bytes, false),
        [0, second, ..] if *second != 0 => utf16(bytes, true),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        },
    };
    // The text is already decoded; a declared UTF-16 encoding would mislead the parser.
    match text.trim_start().strip_prefix("<?xml") {
        Some(rest) => match rest.find("?>") {
            Some(end) => rest[end + 2..].to_owned(),
            None => text,
        },
        None => text,
    }
}

fn dependency_files(dep: &CompositeDependency, out: &mut Vec<String>) {
    out.extend(dep.file_deps.iter().map(|f| f.file.clone()));
    for nested in &dep.nested {
        dependency_files(nested, out);
    }
}

fn file_states(config: &ModuleConfig, data: &Path) -> EvalContext {
    let mut files = Vec::new();
    let mut deps: Vec<&CompositeDependency> = config.module_dependencies.iter().collect();
    for step in config.install_steps.iter().flat_map(|s| &s.steps) {
        deps.extend(step.visible.as_ref());
        for group in step.optional_file_groups.iter().flat_map(|g| &g.groups) {
            for plugin in &group.plugins.plugins {
                let patterns = plugin
                    .type_descriptor
                    .as_ref()
                    .and_then(|t| t.dependency_type.as_ref())
                    .and_then(|t| t.patterns.as_ref());
                deps.extend(
                    patterns
                        .iter()
                        .flat_map(|p| &p.patterns)
                        .map(|p| &p.dependencies),
                );
            }
        }
    }
    if let Some(conditional) = &config.conditional_file_installs {
        deps.extend(
            conditional
                .patterns
                .patterns
                .iter()
                .map(|p| &p.dependencies),
        );
    }
    for dep in deps {
        dependency_files(dep, &mut files);
    }
    let mut context = EvalContext::new();
    for file in files {
        let Some(relative) = clean(&file) else {
            continue;
        };
        // Script extenders and other loaders sit beside the data folder.
        let present = activation::join_ci(data, &relative).is_file()
            || data
                .parent()
                .is_some_and(|game| activation::join_ci(game, &relative).is_file());
        let state = if present {
            FileState::Active
        } else {
            FileState::Missing
        };
        context.set_file_state(file, state);
    }
    context
}

fn usability(kind: PluginType) -> Usability {
    match kind {
        PluginType::Required => Usability::Required,
        PluginType::Recommended => Usability::Recommended,
        PluginType::Optional => Usability::Optional,
        PluginType::CouldBeUsable => Usability::CouldBeUsable,
        PluginType::NotUsable => Usability::NotUsable,
    }
}

fn pick(kind: GroupType) -> Pick {
    match kind {
        GroupType::SelectExactlyOne => Pick::One,
        GroupType::SelectAtMostOne => Pick::AtMostOne,
        GroupType::SelectAtLeastOne => Pick::AtLeastOne,
        GroupType::SelectAll => Pick::All,
        GroupType::SelectAny => Pick::Any,
    }
}

/// A valid selection for a group, starting from saved names or the
/// installer's defaults.
fn settle(pick: Pick, usable: &[Usability], saved: Option<Vec<usize>>) -> Vec<usize> {
    let can = |i: &usize| usable[*i] != Usability::NotUsable;
    let required = (0..usable.len()).filter(|&i| usable[i] == Usability::Required);
    let mut selected: Vec<usize> = match saved {
        Some(saved) => saved.into_iter().filter(can).collect(),
        None => (0..usable.len())
            .filter(|&i| matches!(usable[i], Usability::Required | Usability::Recommended))
            .collect(),
    };
    let first = (0..usable.len()).find(can);
    match pick {
        Pick::All => selected = (0..usable.len()).collect(),
        Pick::One => {
            let choice = required
                .clone()
                .next()
                .or(selected.first().copied())
                .or(first)
                .or((!usable.is_empty()).then_some(0));
            selected = choice.into_iter().collect();
        }
        Pick::AtMostOne => {
            let choice = required.clone().next().or(selected.first().copied());
            selected = choice.into_iter().collect();
        }
        Pick::AtLeastOne | Pick::Any => {
            selected.extend(required);
            if pick == Pick::AtLeastOne && selected.is_empty() {
                selected.extend(first);
            }
        }
    }
    selected.sort_unstable();
    selected.dedup();
    selected
}

fn operation(item: &FileItem) -> Operation {
    let file = item.file_ref();
    Operation {
        source: file.source.clone(),
        destination: file.destination.clone(),
        folder: item.is_folder(),
        priority: file.priority,
    }
}

impl Wizard {
    /// Options for a FOMOD or BAIN archive whose content starts at `root`.
    /// `data` is the game's mod folder, for installer conditions on files.
    pub(super) fn open(
        root: &Path,
        method: &InstallMethod,
        data: &Path,
    ) -> Result<Option<Self>, String> {
        let (title, image, kind) = match method {
            InstallMethod::Fomod { module_config, .. } => {
                let relative = clean(&module_config.to_string_lossy())
                    .ok_or("This mod's installer has an invalid path")?;
                let bytes = fs::read(activation::join_ci(root, &relative))
                    .map_err(|e| format!("Could not read this mod's installer: {e}"))?;
                let config = ModuleConfig::parse(&decode(&bytes))
                    .map_err(|e| format!("Could not read this mod's installer: {e}"))?;
                let image = config
                    .module_image
                    .as_ref()
                    .filter(|image| image.show_image)
                    .map(|image| image.path.clone());
                let context = file_states(&config, data);
                (
                    config.module_name.value.trim().to_owned(),
                    image,
                    Kind::Fomod {
                        config: Box::new(config),
                        context: Box::new(context),
                    },
                )
            }
            InstallMethod::Bain { .. } => {
                let mut packages: Vec<String> = fs::read_dir(root)
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| !name.starts_with("--"))
                    .collect();
                packages.sort_by_key(|name| name.to_lowercase());
                (String::new(), None, Kind::Bain { packages })
            }
            _ => return Ok(None),
        };
        let mut wizard = Self {
            title,
            image: None,
            root: root.to_owned(),
            kind,
            choices: Choices::default(),
            steps: Vec::new(),
            operations: Vec::new(),
        };
        wizard.image = image.and_then(|path| wizard.file(&path));
        wizard.evaluate();
        Ok(Some(wizard))
    }

    fn file(&self, path: &str) -> Option<PathBuf> {
        let relative = clean(path).filter(|p| !p.is_empty())?;
        Some(activation::join_ci(&self.root, &relative)).filter(|p| p.is_file())
    }

    fn saved(&self, step: &str, group: &str, names: &[&str]) -> Option<Vec<usize>> {
        let saved = self.choices.0.get(step)?.get(group)?;
        Some(
            saved
                .iter()
                .filter_map(|name| names.iter().position(|n| n == name))
                .collect(),
        )
    }

    fn evaluate(&mut self) {
        let mut steps = Vec::new();
        let mut operations = Vec::new();
        match &self.kind {
            Kind::Bain { packages } => {
                let names: Vec<&str> = packages.iter().map(String::as_str).collect();
                let usable: Vec<Usability> = packages
                    .iter()
                    .map(|name| {
                        if name.starts_with("00") {
                            Usability::Recommended
                        } else {
                            Usability::Optional
                        }
                    })
                    .collect();
                let selected = settle(
                    Pick::Any,
                    &usable,
                    self.saved("Packages", "Packages", &names),
                );
                operations.extend(selected.iter().map(|&i| Operation {
                    source: packages[i].clone(),
                    destination: String::new(),
                    folder: true,
                    priority: i as i32,
                }));
                steps.push(Step {
                    name: "Packages".into(),
                    groups: vec![Group {
                        name: "Packages".into(),
                        pick: Pick::Any,
                        choices: packages
                            .iter()
                            .enumerate()
                            .map(|(i, name)| Choice {
                                name: name.clone(),
                                description: String::new(),
                                image: None,
                                usability: usable[i],
                                selected: selected.contains(&i),
                            })
                            .collect(),
                    }],
                });
            }
            Kind::Fomod { config, context } => {
                let mut installer =
                    Installer::with_context((**config).clone(), (**context).clone());
                let config = installer.config().clone();
                let mut extra = Vec::new();
                for (si, step) in config
                    .install_steps
                    .iter()
                    .flat_map(|s| &s.steps)
                    .enumerate()
                {
                    if !step
                        .visible
                        .as_ref()
                        .is_none_or(|v| v.evaluate(installer.context()))
                    {
                        continue;
                    }
                    let mut groups = Vec::new();
                    for (gi, group) in step
                        .optional_file_groups
                        .iter()
                        .flat_map(|g| &g.groups)
                        .enumerate()
                    {
                        let plugins = &group.plugins.plugins;
                        let usable: Vec<Usability> = plugins
                            .iter()
                            .map(|p| usability(p.plugin_type_in_context(installer.context())))
                            .collect();
                        let names: Vec<&str> = plugins.iter().map(|p| p.name.as_str()).collect();
                        let kind = pick(group.group_type);
                        let selected =
                            settle(kind, &usable, self.saved(&step.name, &group.name, &names));
                        installer.select(si, gi, selected.clone());
                        for (pi, plugin) in plugins.iter().enumerate() {
                            if selected.contains(&pi) {
                                continue;
                            }
                            for item in plugin.files.iter().flat_map(|f| &f.items) {
                                let file = item.file_ref();
                                if file.always_install
                                    || (file.install_if_usable
                                        && usable[pi] != Usability::NotUsable)
                                {
                                    extra.push(operation(item));
                                }
                            }
                        }
                        groups.push(Group {
                            name: group.name.clone(),
                            pick: kind,
                            choices: plugins
                                .iter()
                                .enumerate()
                                .map(|(pi, plugin)| Choice {
                                    name: plugin.name.clone(),
                                    description: plugin
                                        .description
                                        .as_deref()
                                        .unwrap_or_default()
                                        .trim()
                                        .to_owned(),
                                    image: plugin
                                        .image
                                        .as_ref()
                                        .and_then(|image| self.file(&image.path)),
                                    usability: usable[pi],
                                    selected: selected.contains(&pi),
                                })
                                .collect(),
                        });
                    }
                    steps.push(Step {
                        name: step.name.clone(),
                        groups,
                    });
                }
                operations.extend(
                    installer
                        .resolve()
                        .operations
                        .into_iter()
                        .map(|op| Operation {
                            source: op.source,
                            destination: op.destination,
                            folder: op.is_folder,
                            priority: op.priority,
                        }),
                );
                operations.extend(extra);
            }
        }
        operations.sort_by_key(|op| op.priority);
        self.steps = steps;
        self.operations = operations;
    }

    /// Visible steps for the current choices.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// Whether any group offers the user a real choice.
    pub fn needs_input(&self) -> bool {
        self.steps.iter().flat_map(|s| &s.groups).any(|group| {
            let open = group
                .choices
                .iter()
                .filter(|c| !matches!(c.usability, Usability::Required | Usability::NotUsable))
                .count();
            match group.pick {
                Pick::All => false,
                Pick::One | Pick::AtLeastOne => open > 1,
                Pick::AtMostOne | Pick::Any => open > 0,
            }
        })
    }

    /// Click on a choice in a visible step, following the group's rule.
    pub fn toggle(&mut self, step: usize, group: usize, choice: usize) {
        let Some(g) = self.steps.get(step).and_then(|s| s.groups.get(group)) else {
            return;
        };
        let Some(target) = g.choices.get(choice) else {
            return;
        };
        let mut selected: Vec<usize> = (0..g.choices.len())
            .filter(|&i| g.choices[i].selected)
            .collect();
        let next = match g.pick {
            Pick::All => return,
            _ if target.usability == Usability::NotUsable && !target.selected => return,
            _ if target.usability == Usability::Required && target.selected => return,
            Pick::One => vec![choice],
            Pick::AtMostOne if target.selected => Vec::new(),
            Pick::AtMostOne => vec![choice],
            Pick::AtLeastOne | Pick::Any => {
                if target.selected {
                    selected.retain(|&i| i != choice);
                } else {
                    selected.push(choice);
                }
                if g.pick == Pick::AtLeastOne && selected.is_empty() {
                    return;
                }
                selected
            }
        };
        let names = next.iter().map(|&i| g.choices[i].name.clone()).collect();
        let (step, group) = (self.steps[step].name.clone(), g.name.clone());
        self.choices.0.entry(step).or_default().insert(group, names);
        self.evaluate();
    }

    pub fn choices(&self) -> Choices {
        let mut choices = Choices::default();
        for step in &self.steps {
            let groups = choices.0.entry(step.name.clone()).or_default();
            for group in &step.groups {
                groups.insert(
                    group.name.clone(),
                    group
                        .choices
                        .iter()
                        .filter(|c| c.selected)
                        .map(|c| c.name.clone())
                        .collect(),
                );
            }
        }
        choices
    }

    pub(super) fn apply(&mut self, choices: &Choices) {
        self.choices = choices.clone();
        self.evaluate();
    }

    /// Whether every saved choice still applies unchanged.
    pub(super) fn keeps(&self, saved: &Choices) -> bool {
        let current = self.choices();
        saved.0.iter().all(|(step, groups)| {
            groups
                .iter()
                .all(|(group, names)| current.0.get(step).and_then(|g| g.get(group)) == Some(names))
        })
    }

    /// Copy the chosen files into `staged` and return their paths relative to
    /// the game's mod folder. Later operations (higher FOMOD priority) win.
    pub(super) fn stage(&self, staged: &Path) -> Result<Vec<PathBuf>, String> {
        let mut placed: BTreeMap<String, (PathBuf, PathBuf)> = BTreeMap::new();
        let mut place = |destination: PathBuf, source: PathBuf| {
            let key = destination.to_string_lossy().to_lowercase();
            placed.insert(key, (destination, source));
        };
        for op in &self.operations {
            let source = clean(&op.source).ok_or("This mod's installer has an unsafe path")?;
            let destination =
                clean(&op.destination).ok_or("This mod's installer has an unsafe path")?;
            let path = if source.is_empty() {
                self.root.clone()
            } else {
                activation::join_ci(&self.root, &source)
            };
            if op.folder {
                if !path.is_dir() {
                    continue;
                }
                for entry in walkdir(&path)? {
                    let relative = entry.strip_prefix(&path).map_err(|e| e.to_string())?;
                    place(Path::new(&destination).join(relative), entry);
                }
            } else if path.is_file() {
                // An empty destination keeps the file's path in the archive.
                let destination = if destination.is_empty() {
                    source
                } else {
                    destination
                };
                place(PathBuf::from(destination), path);
            }
        }
        let mut files = Vec::new();
        for (destination, source) in placed.into_values() {
            let target = archive::destination(staged, &destination)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::copy(&source, &target).map_err(|e| e.to_string())?;
            files.push(destination);
        }
        Ok(files)
    }
}

fn walkdir(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(files)
}

#[derive(Deserialize, Serialize)]
struct Request {
    install: PathBuf,
    package: InstalledMod,
    source_file_id: Option<u64>,
    source_revision: Option<String>,
}

const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

impl Manager {
    fn options_dir(&self) -> PathBuf {
        self.data.join("install-options")
    }

    fn options_session(&self, session: &str) -> Result<PathBuf, String> {
        if session.is_empty()
            || session.len() > 32
            || !session.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid install options session".into());
        }
        Ok(self.options_dir().join(session))
    }

    /// Keep the archive until the user has chosen its install options.
    pub(super) fn park_for_options(
        &self,
        target: &Target,
        package: InstalledMod,
        source_file_id: Option<u64>,
        source_revision: Option<String>,
        source: &Path,
    ) -> Result<String, String> {
        if let Ok(entries) = fs::read_dir(self.options_dir()) {
            for entry in entries.flatten() {
                let stale = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > SESSION_TTL);
                if stale {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        let hash = installer::xxh64_file_hex(source).map_err(|e| e.to_string())?;
        let session = launch::hash(format!("{hash}\0{}", package.id).as_bytes());
        let session = session.chars().take(32).collect::<String>();
        let dir = self.options_session(&session)?;
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let archive = dir.join("archive");
        if fs::hard_link(source, &archive).is_err() {
            fs::copy(source, &archive).map_err(|e| e.to_string())?;
        }
        crate::storage::write_json(
            &dir.join("request.json"),
            &Request {
                install: target.install.clone(),
                package,
                source_file_id,
                source_revision,
            },
        )?;
        Ok(session)
    }

    fn options_request(
        &self,
        game: &LibraryGame,
        session: &str,
    ) -> Result<(PathBuf, Request, Target), String> {
        let dir = self.options_session(session)?;
        let bytes = fs::read(dir.join("request.json"))
            .map_err(|_| "This mod's install options have expired. Install it again.")?;
        let request: Request = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        if target.install != request.install {
            return Err("This mod was downloaded for another copy of the game".into());
        }
        Ok((dir, request, target))
    }

    /// The choices offered by a parked FOMOD or BAIN archive.
    pub fn install_options(&self, game: &LibraryGame, session: &str) -> Result<Wizard, String> {
        let (dir, _, target) = self.options_request(game, session)?;
        let files = dir.join("files");
        if !files.is_dir() {
            let partial = dir.join("files.partial");
            let _ = fs::remove_dir_all(&partial);
            archive::extract(&dir.join("archive"), &partial)?;
            fs::rename(&partial, &files).map_err(|e| e.to_string())?;
        }
        let plan = installer::analyze(
            &files,
            &modde_games::game_probe(target.rule.plugin),
            String::new(),
        )
        .map_err(|e| e.to_string())?;
        let content = plan
            .strip_prefix
            .as_ref()
            .map_or_else(|| files.clone(), |p| files.join(p));
        Wizard::open(&content, &plan.method, &target.root.join(&target.mod_root))?
            .ok_or_else(|| "This mod has no install options".into())
    }

    /// Install a parked archive with the user's choices.
    pub fn install_with_options(
        &self,
        game: &LibraryGame,
        session: &str,
        choices: &Choices,
    ) -> Result<Profile, String> {
        install::changes_allowed()?;
        let (dir, request, target) = self.options_request(game, session)?;
        let id = request.package.id.clone();
        target.install_package_with(
            self,
            request.package,
            request.source_file_id,
            request.source_revision,
            &dir.join("archive"),
            modde::Options::Chosen(choices),
            || false,
        )?;
        let _ = fs::remove_dir_all(&dir);
        self.install_modde_requirements(game, &target, &id);
        target.profile(self)
    }

    pub fn discard_install_options(&self, session: &str) {
        if let Ok(dir) = self.options_session(session) {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

pub(super) fn pending_error(session: &str) -> String {
    format!("{PENDING}{session}")
}

#[cfg(test)]
pub(in crate::mods) mod tests {
    use super::*;

    const CONFIG: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<config xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <moduleName>Fixture Textures</moduleName>
  <requiredInstallFiles>
    <folder source="Core" destination="" />
  </requiredInstallFiles>
  <installSteps order="Explicit">
    <installStep name="Resolution">
      <optionalFileGroups order="Explicit">
        <group name="Size" type="SelectExactlyOne">
          <plugins order="Explicit">
            <plugin name="1K">
              <description>Small</description>
              <files><folder source="Options\1K" destination="textures" /></files>
              <conditionFlags><flag name="size">1k</flag></conditionFlags>
              <typeDescriptor><type name="Optional"/></typeDescriptor>
            </plugin>
            <plugin name="2K">
              <description>Large</description>
              <image path="Images\2K.PNG" />
              <files><folder source="options\2k" destination="Textures" /></files>
              <conditionFlags><flag name="size">2k</flag></conditionFlags>
              <typeDescriptor><type name="Recommended"/></typeDescriptor>
            </plugin>
          </plugins>
        </group>
      </optionalFileGroups>
    </installStep>
    <installStep name="Patches">
      <visible><flagDependency flag="size" value="2k"/></visible>
      <optionalFileGroups order="Explicit">
        <group name="Patches" type="SelectAny">
          <plugins order="Explicit">
            <plugin name="Loader patch">
              <description>Needs the script extender</description>
              <files><file source="Patches\Loader.esp" destination="Loader.esp" /></files>
              <typeDescriptor>
                <dependencyType>
                  <defaultType name="NotUsable"/>
                  <patterns><pattern>
                    <dependencies><fileDependency file="skse64_loader.exe" state="Active"/></dependencies>
                    <type name="Recommended"/>
                  </pattern></patterns>
                </dependencyType>
              </typeDescriptor>
            </plugin>
          </plugins>
        </group>
      </optionalFileGroups>
    </installStep>
  </installSteps>
</config>"#;

    fn utf16(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    pub(in crate::mods) fn fixture(root: &Path) {
        for (path, body) in [
            ("Core/Plugin.esp", "core"),
            ("Options/1K/rock.dds", "1k"),
            ("Options/2K/rock.dds", "2k"),
            ("Images/2k.png", "png"),
            ("Patches/Loader.esp", "patch"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        fs::create_dir_all(root.join("fomod")).unwrap();
        fs::write(root.join("fomod/ModuleConfig.xml"), utf16(CONFIG)).unwrap();
    }

    fn method() -> InstallMethod {
        InstallMethod::Fomod {
            module_config: "fomod/ModuleConfig.xml".into(),
            config_toml: None,
        }
    }

    fn names(wizard: &Wizard) -> Vec<String> {
        wizard.steps().iter().map(|s| s.name.clone()).collect()
    }

    #[test]
    fn utf16_installers_follow_flags_file_conditions_and_windows_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("archive");
        fixture(&root);
        let game = dir.path().join("game");
        fs::create_dir_all(game.join("Data")).unwrap();
        let mut wizard = Wizard::open(&root, &method(), &game.join("Data"))
            .unwrap()
            .unwrap();
        assert_eq!(wizard.title, "Fixture Textures");
        assert!(wizard.needs_input());
        // 2K is recommended, so it starts selected and shows the patch step.
        assert_eq!(names(&wizard), ["Resolution", "Patches"]);
        let size = &wizard.steps()[0].groups[0];
        assert!(size.choices[1].selected && !size.choices[0].selected);
        assert!(size.choices[1].image.as_ref().unwrap().ends_with("2k.png"));
        // Without the script extender the patch cannot be chosen.
        let patch = &wizard.steps()[1].groups[0].choices[0];
        assert_eq!(patch.usability, Usability::NotUsable);
        wizard.toggle(1, 0, 0);
        assert!(!wizard.steps()[1].groups[0].choices[0].selected);

        let staged = dir.path().join("staged");
        let mut files = wizard.stage(&staged).unwrap();
        files.sort();
        assert_eq!(
            files,
            [PathBuf::from("Plugin.esp"), "Textures/rock.dds".into()]
        );
        assert_eq!(
            fs::read_to_string(staged.join("Textures/rock.dds")).unwrap(),
            "2k"
        );

        // Choosing 1K hides the patch step and drops its choices.
        wizard.toggle(0, 0, 0);
        assert_eq!(names(&wizard), ["Resolution"]);
        let staged = dir.path().join("staged-1k");
        wizard.stage(&staged).unwrap();
        assert_eq!(
            fs::read_to_string(staged.join("textures/rock.dds")).unwrap(),
            "1k"
        );

        // Saved choices replay on a fresh wizard, as they do for updates.
        let saved = wizard.choices();
        fs::write(game.join("skse64_loader.exe"), b"MZ").unwrap();
        let mut again = Wizard::open(&root, &method(), &game.join("Data"))
            .unwrap()
            .unwrap();
        assert_eq!(
            again.steps()[1].groups[0].choices[0].usability,
            Usability::Recommended
        );
        again.apply(&saved);
        assert!(again.keeps(&saved));
        assert_eq!(names(&again), ["Resolution"]);
    }

    #[test]
    fn group_rules_keep_selections_valid() {
        use Usability::*;
        assert_eq!(settle(Pick::One, &[Optional, Optional], None), [0]);
        assert_eq!(settle(Pick::One, &[NotUsable, Optional], None), [1]);
        assert_eq!(
            settle(Pick::AtMostOne, &[Optional, Optional], None),
            Vec::<usize>::new()
        );
        assert_eq!(
            settle(Pick::Any, &[Required, Optional], Some(vec![1])),
            [0, 1]
        );
        assert_eq!(
            settle(Pick::AtLeastOne, &[Optional, Optional], Some(vec![])),
            [0]
        );
        assert_eq!(settle(Pick::All, &[Optional, NotUsable], None), [0, 1]);
        assert_eq!(
            settle(Pick::Any, &[NotUsable], Some(vec![0])),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn bain_packages_default_to_core_and_merge_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("archive");
        for (path, body) in [
            ("00 Core/Plugin.esp", "core"),
            ("00 Core/textures/a.dds", "core"),
            ("01 Option/textures/a.dds", "option"),
            ("02 Extra/b.txt", "extra"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let method = InstallMethod::Bain {
            selected_subdirs: Vec::new(),
        };
        let mut wizard = Wizard::open(&root, &method, dir.path()).unwrap().unwrap();
        let group = &wizard.steps()[0].groups[0];
        assert_eq!(
            group.choices.iter().map(|c| c.selected).collect::<Vec<_>>(),
            [true, false, false]
        );
        wizard.toggle(0, 0, 1);
        let staged = dir.path().join("staged");
        let mut files = wizard.stage(&staged).unwrap();
        files.sort();
        assert_eq!(
            files,
            [PathBuf::from("Plugin.esp"), "textures/a.dds".into()]
        );
        assert_eq!(
            fs::read_to_string(staged.join("textures/a.dds")).unwrap(),
            "option"
        );
    }

    #[test]
    fn unsafe_installer_paths_are_rejected() {
        assert_eq!(clean(r"Options\2K\"), Some("Options/2K".into()));
        assert_eq!(clean(r"..\outside"), None);
        assert_eq!(clean(r"C:\Windows"), None);
        assert_eq!(clean(""), Some(String::new()));
    }
}
