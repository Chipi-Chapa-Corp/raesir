use super::*;
use super::{activation, fomod, requirements};
use crate::model::Os;
use modde_core::installer::{self, InstallMethod};
use modde_games::GameRegistration;
use std::{collections::HashSet, io};

pub fn can_install(game: &LibraryGame) -> bool {
    check_install(game).is_ok()
}

pub fn check_install(game: &LibraryGame) -> Result<(), &'static str> {
    Target::resolve_checked(game).map(|_| ())
}

pub(super) fn registration(game: &LibraryGame) -> Option<&'static GameRegistration> {
    if !can_discover_mods(game) {
        return None;
    }
    let mut matches = modde_games::all_games().iter().filter(|entry| {
        let id = match game.store.as_str() {
            "steam" => entry.launcher.steam_app_id,
            "epic" | "epic_v2" => entry.launcher.heroic_epic_app_id,
            "gog" => entry.launcher.heroic_gog_app_id,
            _ => None,
        };
        id == Some(&game.id)
    });
    let entry = matches.next()?;
    matches.next().is_none().then_some(entry)
}

/// How to handle a FOMOD or BAIN archive's install options.
pub(super) enum Options<'a> {
    /// Ask the user when the installer offers choices.
    Ask,
    Chosen(&'a fomod::Choices),
    /// Reuse the choices from the previous install, for updates.
    Keep(Option<&'a fomod::Choices>),
}

pub(super) struct Target {
    pub(super) rule: &'static GameRegistration,
    /// The game's installation folder.
    pub(super) install: PathBuf,
    /// Folder that receipts are relative to. It is the installation folder,
    /// except for games that load mods from their Wine prefix (Baldur's Gate 3).
    pub(super) root: PathBuf,
    pub(super) mod_root: PathBuf,
    pub(super) prefix: Option<PathBuf>,
    pub(super) store: String,
}

impl Target {
    pub(super) fn resolve(game: &LibraryGame) -> Option<Self> {
        Self::resolve_checked(game).ok()
    }

    fn resolve_checked(game: &LibraryGame) -> Result<Self, &'static str> {
        let rule = registration(game).ok_or("Raesir can't install mods for this game edition.")?;
        let mut paths = game
            .installations
            .iter()
            .filter(|i| i.os == Os::host() && i.state == "installed")
            .map(|i| Path::new(&i.path))
            .filter(|p| p.is_absolute())
            .filter_map(|p| p.canonicalize().ok())
            .filter(|p| p.is_dir());
        let install = paths
            .next()
            .ok_or("Install the game on this device first.")?;
        if paths.any(|other| other != install) {
            return Err("Raesir found multiple copies of the game.");
        }
        let prefix = activation::prefix(game, &install);
        let unavailable = "Raesir can't locate the game's mod folder.";
        let mod_root = rule
            .plugin
            .mod_root_at(&install, prefix.as_deref())
            .map_err(|_| unavailable)?;
        let (root, mod_root) = match mod_root.strip_prefix(&install) {
            Ok(relative) => (install.clone(), relative.to_owned()),
            // Only accept an outside mod folder that lives in this game's own prefix.
            Err(_) => {
                prefix
                    .as_ref()
                    .filter(|p| mod_root.starts_with(p))
                    .ok_or(unavailable)?;
                (
                    mod_root.parent().ok_or(unavailable)?.to_owned(),
                    PathBuf::from(mod_root.file_name().ok_or(unavailable)?),
                )
            }
        };
        Ok(Self {
            rule,
            install,
            root,
            mod_root,
            prefix,
            store: game.store.clone(),
        })
    }

    pub(super) fn nexus_domain(&self) -> Option<&'static str> {
        self.rule.nexus_domain
    }

    #[cfg(test)]
    pub(super) fn domain(&self) -> &'static str {
        self.rule.nexus_domain.expect("Nexus registration")
    }

    pub(super) fn receipt_dir(&self, manager: &Manager) -> PathBuf {
        manager
            .data
            .join("modde")
            .join(self.rule.game_id)
            .join(launch::hash(self.install.to_string_lossy().as_bytes()))
    }

    fn receipt_path(&self, manager: &Manager, id: &str) -> Result<PathBuf, String> {
        if id.is_empty() {
            return Err("Invalid mod identifier".into());
        }
        let file = if let Some(digits) = id
            .strip_prefix("nexus:")
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            format!("{digits}.json")
        } else {
            let safe = !id.contains("..")
                && id.len() <= 80
                && id.bytes().all(|b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')
                });
            if safe {
                format!("{}.json", id.replace(':', "-"))
            } else {
                format!("pkg-{}.json", launch::hash(id.as_bytes()))
            }
        };
        Ok(self.receipt_dir(manager).join(file))
    }

    fn stage_dir_name(id: &str) -> String {
        let cleaned: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if cleaned.is_empty() || cleaned.len() > 64 {
            format!("mod-{}", launch::hash(id.as_bytes()))
        } else {
            cleaned
        }
    }

    pub(super) fn uses_overlay(&self, manager: &Manager) -> bool {
        manager.overlay_enabled() && self.root == self.install
    }

    pub(super) fn overlay_dirs(&self, manager: &Manager) -> overlay::OverlayDirs {
        overlay::OverlayDirs::for_game(&manager.data, &self.install)
    }

    pub(super) fn order_path(&self, manager: &Manager) -> PathBuf {
        load_order::modde_order_path(&self.receipt_dir(manager))
    }

    pub(super) fn load_order(&self, manager: &Manager) -> load_order::LoadOrderState {
        load_order::LoadOrderState::read(&self.order_path(manager))
    }

    pub(super) fn receipts(&self, manager: &Manager) -> Result<Vec<Receipt>, String> {
        let path = self.receipt_dir(manager);
        let mut receipts = Vec::new();
        match fs::read_dir(&path) {
            Ok(entries) => {
                for entry in entries {
                    let path = entry.map_err(|e| e.to_string())?.path();
                    if path.extension().and_then(|ext| ext.to_str()) == Some("json")
                        && let Some(receipt) = Receipt::read(&path)?
                        && receipt.complete
                    {
                        receipts.push(receipt);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        receipts.sort_by(|a, b| a.package.name.cmp(&b.package.name));
        let order = self.load_order(manager);
        if !order.order.is_empty() {
            receipts.sort_by_key(|r| {
                (
                    order
                        .order
                        .iter()
                        .position(|id| id == &r.package.id)
                        .unwrap_or(usize::MAX),
                    r.package.name.clone(),
                )
            });
        }
        for receipt in &mut receipts {
            receipt.package.enabled = order.is_enabled(&receipt.package.id);
        }
        Ok(receipts)
    }

    pub(super) fn enabled_overlay_layers(
        &self,
        manager: &Manager,
    ) -> Result<Vec<(String, PathBuf)>, String> {
        let dirs = self.overlay_dirs(manager);
        let mut layers = Vec::new();
        for receipt in self.receipts(manager)? {
            if !receipt.package.enabled || !receipt.overlay {
                continue;
            }
            let dir = dirs.mod_layer(&receipt.package.id);
            if dir.is_dir() {
                layers.push((receipt.package.id, dir));
            }
        }
        Ok(layers)
    }

    pub(super) fn mod_plugin_sources(
        &self,
        manager: &Manager,
    ) -> Result<Vec<plugins::ModPluginSource>, String> {
        let Some(spec) = plugins::bethesda_spec(self.rule.game_id) else {
            return Ok(Vec::new());
        };
        let dirs = self.overlay_dirs(manager);
        let data_dir = Path::new(spec.data_dir);
        let data_depth = data_dir.components().count();
        let mut sources = Vec::new();
        for receipt in self.receipts(manager)? {
            if !receipt.package.enabled {
                continue;
            }
            let layer_dir = receipt
                .overlay
                .then(|| dirs.mod_layer(&receipt.package.id))
                .filter(|p| p.is_dir());
            for file in &receipt.files {
                let in_data = file.relative.parent().is_some_and(|parent| {
                    parent.components().count() == data_depth
                        && parent
                            .to_string_lossy()
                            .replace('\\', "/")
                            .eq_ignore_ascii_case(spec.data_dir)
                });
                if !in_data {
                    continue;
                }
                let Some(name) = file.relative.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if plugins::is_plugin_file(name) {
                    sources.push(plugins::ModPluginSource {
                        plugin_name: name.to_owned(),
                        mod_id: receipt.package.id.clone(),
                        mod_name: receipt.package.name.clone(),
                        layer_dir: layer_dir.clone(),
                    });
                }
            }
        }
        Ok(sources)
    }

    pub(super) fn profile(&self, manager: &Manager) -> Result<Profile, String> {
        let path = self.receipt_dir(manager);
        let installed = self
            .receipts(manager)?
            .into_iter()
            .map(|r| r.package)
            .collect();
        Ok(Profile {
            id: "modde".into(),
            name: "Installed on this copy".into(),
            source: "Modde".into(),
            path,
            installed,
            active: true,
        })
    }

    pub(super) fn install(
        &self,
        manager: &Manager,
        id: u64,
        source: &Path,
        name: String,
        version: String,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        let package = InstalledMod {
            id: format!("nexus:{id}"),
            name,
            owner: String::new(),
            version,
            enabled: true,
            local: false,
            dependencies: Vec::new(),
            automatic: false,
            hexium: false,
        };
        self.install_package(manager, package, None, None, source, cancelled)
    }

    pub(super) fn install_package(
        &self,
        manager: &Manager,
        package: InstalledMod,
        source_file_id: Option<u64>,
        source_revision: Option<String>,
        source: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        self.install_package_with(
            manager,
            package,
            source_file_id,
            source_revision,
            source,
            Options::Ask,
            cancelled,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn install_package_with(
        &self,
        manager: &Manager,
        package: InstalledMod,
        source_file_id: Option<u64>,
        source_revision: Option<String>,
        source: &Path,
        options: Options,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let extracted = temp.path().join("archive");
        archive::extract(source, &extracted)?;
        let staged = temp.path().join(Self::stage_dir_name(&package.id));
        let (package_files, chosen) =
            match self.stage(&package.id, source, &extracted, &staged, options) {
                Err(error) if error == fomod::ASK => {
                    let session = manager.park_for_options(
                        self,
                        package,
                        source_file_id,
                        source_revision,
                        source,
                    )?;
                    return Err(fomod::pending_error(&session));
                }
                result => result?,
            };
        let _lease = manager.game_lease(&self.install)?;
        if cancelled()
            || launch::game_running(&self.install)
            || overlay::is_ours_mounted(&manager.data, &self.install)
        {
            return Err("Close the game before installing its mods".into());
        }
        let path = self.receipt_path(manager, &package.id)?;
        let use_overlay = self.uses_overlay(manager);
        let overlay_dirs = self.overlay_dirs(manager);
        let layer_root = overlay_dirs.mod_layer(&package.id);
        if let Some(previous) = Receipt::read(&path)? {
            if previous.complete {
                return Err(
                    "This mod is already installed. Uninstall it before replacing it.".into(),
                );
            }
            if previous.overlay {
                let _ = overlay::remove_any(&layer_root);
            } else {
                previous.remove_files(&self.root)?;
            }
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }

        let publish_root = if use_overlay {
            overlay::remove_any(&layer_root).map_err(|e| e.to_string())?;
            fs::create_dir_all(&layer_root).map_err(|e| e.to_string())?;
            layer_root.clone()
        } else {
            for (file, _) in &package_files {
                let target = archive::destination(&self.root, &file.relative)?;
                if target.symlink_metadata().is_ok() {
                    return Err(format!(
                        "The game already has {}. No files were replaced.",
                        file.relative.display()
                    ));
                }
            }
            self.root.clone()
        };
        let pkg_id = package.id.clone();
        let mut receipt = Receipt {
            package,
            complete: false,
            files: package_files.iter().map(|(file, _)| file.clone()).collect(),
            source_file_id,
            source_revision,
            options: chosen,
            overlay: use_overlay,
        };
        crate::storage::write_json(&path, &receipt)?;
        let mut published = 0;
        let result = (|| {
            for (file, source) in &package_files {
                let target = archive::destination(&publish_root, &file.relative)?;
                publish_file(&staged.join(source), &target)?;
                published += 1;
            }
            receipt.complete = true;
            crate::storage::write_json(&path, &receipt)
        })();
        if let Err(error) = result {
            receipt.complete = false;
            receipt.files.truncate(published);
            crate::storage::write_json(&path, &receipt)?;
            if use_overlay {
                let _ = overlay::remove_any(&layer_root);
            } else {
                receipt.remove_files(&self.root)?;
            }
            fs::remove_file(path).map_err(|e| e.to_string())?;
            return Err(error);
        }
        let mut order = self.load_order(manager);
        let ids: Vec<String> = self
            .receipts(manager)?
            .into_iter()
            .map(|r| r.package.id)
            .collect();
        order.sync_ids(&ids);
        if !order.order.iter().any(|existing| existing == &pkg_id) {
            order.order.push(pkg_id);
        }
        let _ = order.write(&self.order_path(manager));
        if !use_overlay {
            activation::refresh(self, manager);
        }
        Ok(())
    }

    pub(super) fn replace_package(
        &self,
        manager: &Manager,
        package: InstalledMod,
        source_file_id: Option<u64>,
        source_revision: Option<String>,
        source: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        let saved = Receipt::read(&self.receipt_path(manager, &package.id)?)?
            .and_then(|receipt| receipt.options);
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let extracted = temp.path().join("archive");
        archive::extract(source, &extracted)?;
        let staged = temp.path().join(Self::stage_dir_name(&package.id));
        let (package_files, chosen) = self.stage(
            &package.id,
            source,
            &extracted,
            &staged,
            Options::Keep(saved.as_ref()),
        )?;
        let _lease = manager.game_lease(&self.install)?;
        if cancelled()
            || launch::game_running(&self.install)
            || overlay::is_ours_mounted(&manager.data, &self.install)
        {
            return Err("Close the game before updating its mods".into());
        }
        let path = self.receipt_path(manager, &package.id)?;
        let previous = Receipt::read(&path)?.ok_or("This mod has no Raesir install receipt")?;
        let use_overlay = previous.overlay || self.uses_overlay(manager);
        let layer_root = self.overlay_dirs(manager).mod_layer(&package.id);
        let publish_root = if use_overlay {
            if !previous.overlay {
                previous.remove_files(&self.root)?;
            }
            overlay::remove_any(&layer_root).map_err(|e| e.to_string())?;
            fs::create_dir_all(&layer_root).map_err(|e| e.to_string())?;
            layer_root.clone()
        } else {
            let owned: HashSet<PathBuf> = previous
                .files
                .iter()
                .map(|f| f.relative.clone())
                .collect();
            for (file, _) in &package_files {
                if owned.contains(&file.relative) {
                    continue;
                }
                let target = archive::destination(&self.root, &file.relative)?;
                if target.symlink_metadata().is_ok() {
                    return Err(format!(
                        "The game already has {}. No files were replaced.",
                        file.relative.display()
                    ));
                }
            }
            previous.remove_files(&self.root)?;
            self.root.clone()
        };
        let mut receipt = Receipt {
            package,
            complete: false,
            files: package_files.iter().map(|(file, _)| file.clone()).collect(),
            source_file_id,
            source_revision,
            options: chosen,
            overlay: use_overlay,
        };
        crate::storage::write_json(&path, &receipt)?;
        let mut published = 0;
        let result = (|| {
            for (file, source) in &package_files {
                let target = archive::destination(&publish_root, &file.relative)?;
                publish_file(&staged.join(source), &target)?;
                published += 1;
            }
            receipt.complete = true;
            crate::storage::write_json(&path, &receipt)
        })();
        if let Err(error) = result {
            receipt.complete = false;
            receipt.files.truncate(published);
            let _ = crate::storage::write_json(&path, &receipt);
            if use_overlay {
                let _ = overlay::remove_any(&layer_root);
            } else {
                let _ = receipt.remove_files(&self.root);
            }
            let _ = fs::remove_file(&path);
            if !use_overlay {
                activation::refresh(self, manager);
            }
            return Err(error);
        }
        if !use_overlay {
            activation::refresh(self, manager);
        }
        Ok(())
    }

    fn stage(
        &self,
        id: &str,
        source: &Path,
        extracted: &Path,
        staged: &Path,
        options: Options,
    ) -> Result<(Vec<(InstalledFile, PathBuf)>, Option<fomod::Choices>), String> {
        let plugin = self.rule.plugin;
        let source_hash = installer::xxh64_file_hex(source).map_err(|e| e.to_string())?;
        let mut plan = installer::analyze(extracted, &modde_games::game_probe(plugin), source_hash)
            .map_err(|e| e.to_string())?;
        // Unwrap ScriptMerge to its underlying base install method when ready.
        if let InstallMethod::ScriptMerge { base, .. } = plan.method {
            plan.method = *base;
        }
        let content = plan
            .strip_prefix
            .as_ref()
            .map_or_else(|| extracted.to_owned(), |p| extracted.join(p));
        if let Some(mut wizard) =
            fomod::Wizard::open(&content, &plan.method, &self.root.join(&self.mod_root))?
        {
            match options {
                Options::Chosen(choices) => wizard.apply(choices),
                Options::Keep(Some(saved)) => {
                    wizard.apply(saved);
                    if !wizard.keeps(saved) {
                        return Err(fomod::CHANGED.into());
                    }
                }
                Options::Keep(None) if wizard.needs_input() => return Err(fomod::CHANGED.into()),
                Options::Ask if wizard.needs_input() => return Err(fomod::ASK.into()),
                Options::Keep(None) | Options::Ask => {}
            }
            let sources = wizard.stage(staged)?;
            let files = self.collect(staged, &self.mod_root, sources, false)?;
            return Ok((files, Some(wizard.choices())));
        }
        if !plan.method.is_ready() {
            return Err(match plan.method {
                InstallMethod::Unknown { .. } => {
                    "Modde could not recognize this archive layout".into()
                }
                _ => format!(
                    "This archive needs a {} installer with file choices",
                    plan.method.label()
                ),
            });
        }
        let base = match &plan.method {
            InstallMethod::MultiRootOverlay { .. } | InstallMethod::REDmod { .. } => PathBuf::new(),
            InstallMethod::DllOverlay { .. } => plugin
                .executable_dir(&self.install)
                .strip_prefix(&self.root)
                .map_err(|_| "This loader uses a directory outside the game")?
                .to_owned(),
            InstallMethod::BareExtract => {
                let effective = plan
                    .strip_prefix
                    .as_ref()
                    .map_or_else(|| extracted.to_owned(), |p| extracted.join(p));
                self.bare_root(&effective)?
            }
            InstallMethod::DirectoryModFromXml {
                marker,
                id_attr,
                fallback_name,
            } => {
                let effective = plan
                    .strip_prefix
                    .as_ref()
                    .map_or_else(|| extracted.to_owned(), |p| extracted.join(p));
                let marker = archive::destination(&effective, marker)?;
                let xml = fs::read_to_string(marker).map_err(|e| e.to_string())?;
                let name = roxmltree::Document::parse(&xml)
                    .ok()
                    .and_then(|doc| {
                        doc.descendants()
                            .find_map(|node| node.attribute(id_attr.as_str()).map(str::to_owned))
                    })
                    .or_else(|| fallback_name.clone())
                    .unwrap_or_else(|| Self::stage_dir_name(id));
                if Path::new(&name).components().count() != 1 {
                    return Err("The module has an invalid directory name".into());
                }
                archive::destination(staged, Path::new(&name))?;
                plan.method = InstallMethod::DirectoryMod {
                    directory_name: Some(name),
                };
                self.mod_root.clone()
            }
            InstallMethod::UserConfigOverlay { .. } | InstallMethod::ScriptMerge { .. } => {
                return Err(format!(
                    "This archive needs the {} deployment step in Modde",
                    plan.method.label()
                ));
            }
            _ => self.mod_root.clone(),
        };
        let dll_overlay = matches!(&plan.method, InstallMethod::DllOverlay { .. });
        let is_redmod = matches!(&plan.method, InstallMethod::REDmod { .. });
        installer::execute(&mut plan, extracted, staged).map_err(|e| e.to_string())?;
        // `modde-core` stages REDmod under `staged/mods/<dir>/<rel>` with
        // `origin_rel_path` holding `mods/<dir>/<rel>` and `rel_path` holding `<rel>`.
        let sources = plan
            .staged_files
            .into_iter()
            .map(|file| {
                PathBuf::from(if is_redmod {
                    file.origin_rel_path
                } else {
                    file.rel_path
                })
            })
            .collect();
        Ok((self.collect(staged, &base, sources, dll_overlay)?, None))
    }

    /// Staged files with their destinations relative to [`Target::root`].
    fn collect(
        &self,
        staged: &Path,
        base: &Path,
        sources: Vec<PathBuf>,
        dll_overlay: bool,
    ) -> Result<Vec<(InstalledFile, PathBuf)>, String> {
        let mut destinations = HashSet::new();
        let mut files = Vec::new();
        for source in sources {
            let file_path = archive::destination(staged, &source)?;
            let payload = if dll_overlay {
                source
                    .strip_prefix("__dll_overlay__")
                    .map_err(|_| "Invalid loader overlay path")?
            } else {
                &source
            };
            let relative = existing_case(&self.root, &base.join(payload))?;
            if !destinations.insert(relative.to_string_lossy().to_lowercase()) {
                return Err("The mod contains conflicting filenames".into());
            }
            let hash = installer::xxh64_file_hex(&file_path).map_err(|e| e.to_string())?;
            files.push((InstalledFile { relative, hash }, source));
        }
        if files.is_empty() {
            return Err("The archive has no installable files".into());
        }
        Ok(files)
    }

    fn bare_root(&self, layout: &Path) -> Result<PathBuf, String> {
        // Some recognized bare archives mirror game-root directories even when
        // the plugin also exposes a separate mod folder. Require the installed
        // layout to confirm that routing before placing files at the root.
        let mut directories = Vec::new();
        for entry in fs::read_dir(layout).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                directories.push(entry.file_name());
            } else if !["txt", "md"].iter().any(|ext| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|p| p.eq_ignore_ascii_case(ext))
            }) {
                return Ok(self.mod_root.clone());
            }
        }
        if !directories.is_empty()
            && directories.iter().all(|dir| {
                existing_case(&self.root, Path::new(dir))
                    .is_ok_and(|rel| self.root.join(rel).is_dir())
                    && !self.root.join(&self.mod_root).join(dir).is_dir()
            })
        {
            Ok(PathBuf::new())
        } else {
            Ok(self.mod_root.clone())
        }
    }

    pub(super) fn uninstall(&self, manager: &Manager, id: u64) -> Result<(), String> {
        self.uninstall_package(manager, &format!("nexus:{id}"))
    }

    pub(super) fn uninstall_package(&self, manager: &Manager, id: &str) -> Result<(), String> {
        let _lease = manager.game_lease(&self.install)?;
        if launch::game_running(&self.install) || overlay::is_ours_mounted(&manager.data, &self.install) {
            return Err("Close the game before removing its mods".into());
        }
        let path = self.receipt_path(manager, id)?;
        let receipt = Receipt::read(&path)?.ok_or("This mod has no Raesir install receipt")?;
        if receipt.overlay {
            let layer_root = self.overlay_dirs(manager).mod_layer(id);
            overlay::remove_any(&layer_root).map_err(|e| e.to_string())?;
        } else {
            receipt.remove_files(&self.root)?;
        }
        fs::remove_file(path).map_err(|e| e.to_string())?;
        let mut order = self.load_order(manager);
        order.order.retain(|existing| existing != id);
        order.disabled.remove(id);
        let _ = order.write(&self.order_path(manager));
        if !receipt.overlay {
            activation::refresh(self, manager);
        }
        Ok(())
    }

    /// Record the package IDs a mod requires, so uninstalling keeps or removes
    /// automatic dependencies correctly.
    pub(super) fn set_dependencies(
        &self,
        manager: &Manager,
        id: &str,
        dependencies: Vec<String>,
    ) -> Result<(), String> {
        let path = self.receipt_path(manager, id)?;
        let Some(mut receipt) = Receipt::read(&path)? else {
            return Ok(());
        };
        if receipt.package.dependencies == dependencies {
            return Ok(());
        }
        receipt.package.dependencies = dependencies;
        crate::storage::write_json(&path, &receipt)
    }

    /// Installed files relative to [`Target::root`], across all complete non-overlay receipts.
    pub(super) fn installed_files(&self, manager: &Manager) -> Result<Vec<PathBuf>, String> {
        Ok(self
            .receipts(manager)?
            .into_iter()
            .filter(|receipt| !receipt.overlay && receipt.package.enabled)
            .flat_map(|receipt| receipt.files.into_iter().map(|file| file.relative))
            .collect())
    }
}

impl Manager {
    pub fn modde_profile(&self, game: &LibraryGame) -> Result<Option<Profile>, String> {
        let Some(target) = Target::resolve(game) else {
            return Ok(None);
        };
        target.profile(self).map(Some)
    }

    pub fn install_modde(&self, game: &LibraryGame, package: &str) -> Result<Profile, String> {
        install::changes_allowed()?;
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        let (installed, file, revision, archive) = self.modde_download(game, package, || false)?;
        let id = installed.id.clone();
        target.install_package(self, installed, file, revision, archive.path(), || false)?;
        self.install_modde_requirements(game, &target, &id);
        target.profile(self)
    }

    /// Download a GameBanana, ModWorkshop or Hexium mod for a Modde game, with
    /// the source file and revision used for update checks.
    pub(super) fn modde_download(
        &self,
        game: &LibraryGame,
        package: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<(InstalledMod, Option<u64>, Option<String>, tempfile::NamedTempFile), String> {
        if let Some(rest) = package.strip_prefix("gamebanana:") {
            let parts: Vec<&str> = rest.split(':').collect();
            let (pkg_id, file_id) = match parts.as_slice() {
                [kind @ ("mods" | "sounds"), id, file] => (
                    format!("gamebanana:{kind}:{id}"),
                    file.parse::<u64>()
                        .map_err(|_| "Invalid GameBanana file ID")?,
                ),
                [kind @ ("mods" | "sounds"), id] => {
                    let pkg_id = format!("gamebanana:{kind}:{id}");
                    match self.gamebanana_files_for_game(game, &pkg_id)?.as_slice() {
                        [only] => (pkg_id, only.id),
                        [] => return Err("GameBanana lists no installable file".into()),
                        _ => return Err("Choose a GameBanana file first".into()),
                    }
                }
                _ => return Err("Choose a GameBanana file first".into()),
            };
            let (installed, revision, archive) =
                self.gamebanana_download_for_game(game, &pkg_id, file_id, cancelled)?;
            Ok((installed, Some(file_id), revision, archive))
        } else if let Some(rest) = package.strip_prefix("modworkshop:") {
            let (pkg_id, file_id) = match rest.split_once(':') {
                Some((id, file)) => (
                    format!("modworkshop:{id}"),
                    Some(
                        file.parse::<u64>()
                            .map_err(|_| "Invalid ModWorkshop file ID")?,
                    ),
                ),
                None => (format!("modworkshop:{rest}"), None),
            };
            let (installed, fid, revision, archive) =
                self.modworkshop_download_for_game(game, &pkg_id, file_id, cancelled)?;
            Ok((installed, Some(fid), Some(revision), archive))
        } else if let Some((Some(slug), full_name)) = hexium::parse_id(package) {
            let (installed, archive) = self.hexium_download_archive(slug, full_name, cancelled)?;
            let version = installed.version.clone();
            Ok((installed, None, Some(version), archive))
        } else {
            Err("Unsupported mod source for Modde installation".into())
        }
    }

    /// Re-apply plugin lists before a launch, e.g. once the game's first run
    /// has created its Proton profile. Problems show on the mods page.
    pub fn activate_modde(&self, game: &LibraryGame) {
        if let Some(target) = Target::resolve(game)
            && let Ok(_lease) = self.game_lease(&target.install)
        {
            activation::refresh(&target, self);
        }
    }

    pub fn uninstall_modde(&self, game: &LibraryGame, package: &str) -> Result<Profile, String> {
        install::changes_allowed()?;
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        // Automatic dependencies go with the last mod that needs them.
        let plan = target.profile(self)?.removal_plan(package)?;
        target.uninstall_package(self, package)?;
        requirements::forget(&target, self, package);
        for orphan in plan.iter().skip(1) {
            if let Err(error) = target.uninstall_package(self, &orphan.id) {
                eprintln!("Could not remove unused dependency {}: {error}", orphan.id);
            } else {
                requirements::forget(&target, self, &orphan.id);
            }
        }
        target.profile(self)
    }

    pub(super) fn update_modde_game(
        &self,
        game: &LibraryGame,
        target: &Target,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<String>, String> {
        use std::sync::atomic::Ordering;
        let receipts = target.receipts(self)?;
        let mut updated = Vec::new();
        for receipt in receipts {
            if cancel.load(Ordering::Relaxed) {
                return Err("Deferred: Application is closing".into());
            }
            if launch::game_running(&target.install) {
                return Err("Deferred: Game is currently running".into());
            }
            let id = &receipt.package.id;
            if id.starts_with("gamebanana:") {
                let Some(file_id) = receipt.source_file_id else {
                    continue;
                };
                let Ok(Some((latest_fid, latest_rev, latest_ver))) =
                    self.gamebanana_latest_file_revision(id, file_id)
                else {
                    continue;
                };
                let changed = receipt
                    .source_revision
                    .as_deref()
                    .is_some_and(|old| old != latest_rev)
                    || (!latest_ver.is_empty() && latest_ver != receipt.package.version);
                if !changed {
                    continue;
                }
                let (installed, rev, archive) =
                    self.gamebanana_download_for_game(game, id, latest_fid, || {
                        cancel.load(Ordering::Relaxed)
                    })?;
                target.replace_package(
                    self,
                    installed,
                    Some(latest_fid),
                    rev.or(Some(latest_rev)),
                    archive.path(),
                    || cancel.load(Ordering::Relaxed),
                )?;
                updated.push(id.clone());
            } else if id.starts_with("modworkshop:") {
                let Ok(Some((latest_fid, latest_rev, _))) =
                    self.modworkshop_latest_revision(id, receipt.source_file_id)
                else {
                    continue;
                };
                let changed = receipt
                    .source_revision
                    .as_deref()
                    .is_some_and(|old| old != latest_rev);
                if !changed {
                    continue;
                }
                let (installed, fid, rev, archive) =
                    self.modworkshop_download_for_game(game, id, Some(latest_fid), || {
                        cancel.load(Ordering::Relaxed)
                    })?;
                target.replace_package(
                    self,
                    installed,
                    Some(fid),
                    Some(rev),
                    archive.path(),
                    || cancel.load(Ordering::Relaxed),
                )?;
                updated.push(id.clone());
            } else if let Some((Some(slug), full_name)) = hexium::parse_id(id) {
                let Ok((index, _)) = self.hexium_catalog(slug, true) else {
                    continue;
                };
                let Some(latest_ver) = index
                    .get_package_by_full_name(full_name)
                    .and_then(|pkg| pkg.latest_version().and_then(|v| v.version_number.clone()))
                    .filter(|v| !v.is_empty())
                else {
                    continue;
                };
                if latest_ver == receipt.package.version {
                    continue;
                }
                let (installed, archive) =
                    self.hexium_download_archive(slug, full_name, || {
                        cancel.load(Ordering::Relaxed)
                    })?;
                let ver = installed.version.clone();
                target.replace_package(
                    self,
                    installed,
                    None,
                    Some(ver),
                    archive.path(),
                    || cancel.load(Ordering::Relaxed),
                )?;
                updated.push(id.clone());
            }
        }
        Ok(updated)
    }

    pub fn import_local_modde(
        &self,
        game: &LibraryGame,
        archive: &Path,
    ) -> Result<Profile, String> {
        install::changes_allowed()?;
        if !archive.is_file() {
            return Err("Choose a mod archive to install".into());
        }
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        let name = archive
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Local mod")
            .to_owned();
        let hash = installer::xxh64_file_hex(archive).map_err(|e| e.to_string())?;
        let package = InstalledMod {
            id: format!("local:{hash}"),
            name,
            owner: String::new(),
            version: String::new(),
            enabled: true,
            local: true,
            dependencies: Vec::new(),
            automatic: false,
            hexium: false,
        };
        target.install_package(self, package, None, None, archive, || false)?;
        target.profile(self)
    }

    /// Moves files written by the game into `overwrite/` into a new local mod
    /// at the end of the load order.
    pub fn promote_overwrite_to_mod(
        &self,
        game: &LibraryGame,
        name: &str,
    ) -> Result<Profile, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        let _lease = self.game_lease(&target.install)?;
        if launch::game_running(&target.install)
            || overlay::is_ours_mounted(&self.data, &target.install)
        {
            return Err("Close the game before turning overwrite files into a mod".into());
        }
        let dirs = target.overlay_dirs(self);
        let overwrite = dirs.overwrite();
        let summary = overlay::overwrite_summary(&overwrite);
        if summary.files == 0 {
            return Err("The overwrite folder has no written files".into());
        }
        let trimmed = name.trim();
        let display_name = if trimmed.is_empty() {
            "Overwrite"
        } else {
            trimmed
        };
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let id = format!("local:overwrite-{}", &suffix[..8]);
        let layer_root = dirs.mod_layer(&id);
        fs::create_dir_all(&layer_root).map_err(|e| e.to_string())?;
        let moved = match overlay::move_overwrite_files(&overwrite, &layer_root) {
            Ok(files) if !files.is_empty() => files,
            Ok(_) => {
                let _ = overlay::remove_any(&layer_root);
                return Err("The overwrite folder has no written files".into());
            }
            Err(error) => {
                let _ = overlay::move_overwrite_files(&layer_root, &overwrite);
                let _ = overlay::remove_any(&layer_root);
                return Err(format!("Could not move overwrite files: {error}"));
            }
        };
        let mut files = Vec::with_capacity(moved.len());
        for relative in moved {
            let full = layer_root.join(&relative);
            let hash = installer::xxh64_file_hex(&full).map_err(|e| e.to_string())?;
            files.push(InstalledFile { relative, hash });
        }
        let receipt = Receipt {
            package: InstalledMod {
                id: id.clone(),
                name: display_name.to_owned(),
                owner: String::new(),
                version: String::new(),
                enabled: true,
                local: true,
                dependencies: Vec::new(),
                automatic: false,
                hexium: false,
            },
            complete: true,
            files,
            source_file_id: None,
            source_revision: None,
            options: None,
            overlay: true,
        };
        let receipt_path = target.receipt_path(self, &id)?;
        crate::storage::write_json(&receipt_path, &receipt)?;
        let mut order = target.load_order(self);
        let ids: Vec<String> = target
            .receipts(self)?
            .into_iter()
            .map(|r| r.package.id)
            .collect();
        order.sync_ids(&ids);
        let _ = order.write(&target.order_path(self));
        target.profile(self)
    }

    pub fn mod_conflicts(&self, game: &LibraryGame) -> load_order::ConflictReport {
        let Some(target) = Target::resolve(game) else {
            return load_order::ConflictReport::default();
        };
        let Ok(receipts) = target.receipts(self) else {
            return load_order::ConflictReport::default();
        };
        let dirs = target.overlay_dirs(self);
        let sets: Vec<load_order::ModFileSet> = receipts
            .into_iter()
            .filter(|r| r.package.enabled)
            .map(|r| {
                let files = if r.overlay {
                    let layer = dirs.mod_layer(&r.package.id);
                    if layer.is_dir() {
                        load_order::collect_layer_files(&layer)
                    } else {
                        r.files
                            .into_iter()
                            .map(|f| f.relative.to_string_lossy().replace('\\', "/"))
                            .collect()
                    }
                } else {
                    r.files
                        .into_iter()
                        .map(|f| f.relative.to_string_lossy().replace('\\', "/"))
                        .collect()
                };
                load_order::ModFileSet {
                    id: r.package.id,
                    name: r.package.name,
                    files,
                }
            })
            .collect();
        load_order::compute_conflicts(&sets)
    }

    pub fn reorder_mod(
        &self,
        game: &LibraryGame,
        id: &str,
        target_index: usize,
    ) -> Result<Option<Profile>, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = Target::resolve(game) else {
            return Ok(None);
        };
        let receipts = target.receipts(self)?;
        let ids: Vec<String> = receipts.iter().map(|r| r.package.id.clone()).collect();
        let mut order = target.load_order(self);
        order.sync_ids(&ids);
        if order.move_to(id, target_index) {
            order.write(&target.order_path(self))?;
        }
        target.profile(self).map(Some)
    }

    pub fn move_mod(
        &self,
        game: &LibraryGame,
        id: &str,
        delta: isize,
    ) -> Result<Option<Profile>, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = Target::resolve(game) else {
            return Ok(None);
        };
        let receipts = target.receipts(self)?;
        let ids: Vec<String> = receipts.iter().map(|r| r.package.id.clone()).collect();
        let mut order = target.load_order(self);
        order.sync_ids(&ids);
        if order.move_by(id, delta) {
            order.write(&target.order_path(self))?;
        }
        target.profile(self).map(Some)
    }

    pub fn set_mod_enabled(
        &self,
        game: &LibraryGame,
        id: &str,
        enabled: bool,
    ) -> Result<Option<Profile>, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = Target::resolve(game) else {
            return Ok(None);
        };
        let receipts = target.receipts(self)?;
        let ids: Vec<String> = receipts.iter().map(|r| r.package.id.clone()).collect();
        let mut order = target.load_order(self);
        order.sync_ids(&ids);
        order.set_enabled(id, enabled);
        order.write(&target.order_path(self))?;
        target.profile(self).map(Some)
    }

    pub fn detected_script_extender(
        &self,
        game: &LibraryGame,
    ) -> Option<(dll_overrides::DetectedExtender, bool)> {
        let target = Target::resolve(game)?;
        let layers = target.enabled_overlay_layers(self).ok()?;
        let found = dll_overrides::detect_script_extenders(&target.install, &layers);
        let extender = found.into_iter().next()?;
        let enabled = target.load_order(self).use_script_extender();
        Some((extender, enabled))
    }

    pub fn set_use_script_extender(&self, game: &LibraryGame, enabled: bool) -> Result<(), String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        let mut order = target.load_order(self);
        order.use_script_extender = Some(enabled);
        order.write(&target.order_path(self))
    }

    pub fn bethesda_plugins(&self, game: &LibraryGame) -> Vec<plugins::PluginEntry> {
        let Some(target) = Target::resolve(game) else {
            return Vec::new();
        };
        let Some(spec) = plugins::bethesda_spec(target.rule.game_id) else {
            return Vec::new();
        };
        let Ok(sources) = target.mod_plugin_sources(self) else {
            return Vec::new();
        };
        let state = plugins::PluginListState::read(&plugins::plugin_state_path(
            &target.receipt_dir(self),
        ));
        plugins::resolve_plugins(&spec, &sources, &state)
    }

    pub fn set_bethesda_plugin_enabled(
        &self,
        game: &LibraryGame,
        plugin: &str,
        enabled: bool,
    ) -> Result<Vec<plugins::PluginEntry>, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        let spec = plugins::bethesda_spec(target.rule.game_id)
            .ok_or("This game does not use Bethesda plugins")?;
        let path = plugins::plugin_state_path(&target.receipt_dir(self));
        let mut state = plugins::PluginListState::read(&path);
        let sources = target.mod_plugin_sources(self)?;
        let current = plugins::resolve_plugins(&spec, &sources, &state);
        state.order = current.iter().map(|p| p.name.clone()).collect();
        state.set_enabled(plugin, enabled);
        state.write(&path)?;
        Ok(plugins::resolve_plugins(&spec, &sources, &state))
    }

    pub fn move_bethesda_plugin(
        &self,
        game: &LibraryGame,
        plugin: &str,
        delta: isize,
    ) -> Result<Vec<plugins::PluginEntry>, String> {
        install::changes_allowed()?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let target = Target::resolve(game).ok_or("No supported local game installation")?;
        let spec = plugins::bethesda_spec(target.rule.game_id)
            .ok_or("This game does not use Bethesda plugins")?;
        let path = plugins::plugin_state_path(&target.receipt_dir(self));
        let mut state = plugins::PluginListState::read(&path);
        let sources = target.mod_plugin_sources(self)?;
        let current = plugins::resolve_plugins(&spec, &sources, &state);
        state.order = current.iter().map(|p| p.name.clone()).collect();
        if state.move_by(plugin, delta) {
            state.write(&path)?;
        }
        Ok(plugins::resolve_plugins(&spec, &sources, &state))
    }
}

fn existing_case(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    archive::destination(root, relative)?;
    let path = modde_core::fs::case_match_path(root, relative).map_err(|e| e.to_string())?;
    let resolved = path.strip_prefix(root).map_err(|_| "Invalid mod path")?;
    archive::destination(root, resolved)?;
    Ok(resolved.to_owned())
}

fn publish_file(source: &Path, target: &Path) -> Result<(), String> {
    let parent = target.parent().ok_or("Mod file has no parent directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    fs::copy(source, temp.path()).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist_noclobber(target)
        .map_err(|e| format!("Could not install {}: {e}", target.display()))?;
    Ok(())
}

#[derive(Clone, Deserialize, Serialize)]
struct InstalledFile {
    relative: PathBuf,
    hash: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Receipt {
    pub(super) package: InstalledMod,
    pub(super) complete: bool,
    files: Vec<InstalledFile>,
    #[serde(default)]
    pub(super) source_file_id: Option<u64>,
    #[serde(default)]
    pub(super) source_revision: Option<String>,
    /// FOMOD or BAIN choices, reused when the mod updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    options: Option<fomod::Choices>,
    #[serde(default)]
    pub(super) overlay: bool,
}

impl Receipt {
    fn read(path: &Path) -> Result<Option<Self>, String> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| e.to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn remove_files(&self, root: &Path) -> Result<(), String> {
        let mut paths = Vec::new();
        for file in &self.files {
            let path = archive::destination(root, &file.relative)?;
            match fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => {
                    let hash = installer::xxh64_file_hex(&path).map_err(|e| e.to_string())?;
                    if hash != file.hash {
                        return Err(format!(
                            "The mod file {} was changed since installation",
                            file.relative.display()
                        ));
                    }
                    paths.push(path);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => {
                    return Err(format!(
                        "Could not verify mod file {}",
                        file.relative.display()
                    ));
                }
            }
        }
        for path in paths {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Installation;
    use std::io::Write;

    fn game(store: &str, id: &str, root: &Path) -> LibraryGame {
        crate::catalog::entry(
            store,
            id,
            "Display name is irrelevant",
            vec![Installation {
                library: root.to_string_lossy().into_owned(),
                path: root.to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "fixture",
        )
    }

    fn write_archive(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (path, contents) in files {
            zip.start_file(*path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(contents.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn registry_matches_store_and_local_edition() {
        let temp = tempfile::tempdir().unwrap();
        let mut cyberpunk = game("steam", "1091500", temp.path());
        assert_eq!(
            Target::resolve(&cyberpunk).unwrap().domain(),
            "cyberpunk2077"
        );
        assert!(Target::resolve(&game("epic", "1091500", temp.path())).is_none());
        assert!(Target::resolve(&game("xbox", "1091500", temp.path())).is_none());
        cyberpunk
            .installations
            .push(cyberpunk.installations[0].clone());
        assert_eq!(check_install(&cyberpunk), Ok(()));
        let other = temp.path().join("another-copy");
        fs::create_dir(&other).unwrap();
        cyberpunk.installations[1].path = other.to_string_lossy().into_owned();
        assert_eq!(
            check_install(&cyberpunk),
            Err("Raesir found multiple copies of the game.")
        );
        cyberpunk.installations.pop();
        cyberpunk.installations[0].state = "unavailable".into();
        assert_eq!(
            check_install(&cyberpunk),
            Err("Install the game on this device first.")
        );
    }

    #[test]
    fn standard_stardew_archive_uses_the_same_nexus_importer() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let root = workspace.join("game");
        fs::create_dir(&root).unwrap();
        let steam = game("steam", "413150", &root);
        let xbox = game("xbox", "9MWR1NC6VQ6L", &root);
        let archive = workspace.join("fixture.zip");
        let manifest = r#"{"Name":"Fixture","UniqueID":"Test.Fixture","Version":"1.0.0"}"#;
        write_archive(&archive, &[("Fixture/manifest.json", manifest)]);
        let url = "https://www.nexusmods.com/stardewvalley/mods/42";
        assert!(manager.import_nexus(&xbox, url, &archive, "").is_err());
        let snapshot = manager.import_nexus(&steam, url, &archive, "").unwrap();
        assert_eq!(snapshot.profiles[0].source, "Modde");
        assert_eq!(snapshot.profiles[0].installed[0].id, "nexus:42");
        assert!(manager.summary(&steam).is_none());
        let file = root.join("Mods/nexus-42/manifest.json");
        assert_eq!(fs::read_to_string(&file).unwrap(), manifest);
        manager.uninstall_nexus(&steam, "nexus:42").unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn installs_and_removes_modde_layouts_without_replacing_existing_files() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let fixtures = [
            (
                "1091500",
                "cyberpunk2077",
                "Archive",
                "wrapper/archive/pc/mod/test.archive",
                "Archive/pc/mod/test.archive",
            ),
            (
                "489830",
                "skyrimspecialedition",
                "Data",
                "wrapper/Data/test.esp",
                "Data/test.esp",
            ),
            (
                "292030",
                "witcher3",
                "Mods",
                "wrapper/mods/modFixture/data.bundle",
                "Mods/modFixture/data.bundle",
            ),
        ];
        for (name, domain, existing_folder, packed, installed) in fixtures {
            let root = workspace.join(name);
            fs::create_dir_all(root.join(existing_folder)).unwrap();
            let target = Target::resolve(&game("steam", name, &root)).unwrap();
            assert_eq!(target.domain(), domain);
            let game = game("steam", name, &root);
            let empty = manager.nexus_snapshot(&game, false).unwrap().unwrap();
            assert_eq!(empty.profiles[0].source, "Modde");
            let archive = workspace.join(format!("{name}.zip"));
            write_archive(&archive, &[(packed, "payload")]);
            let path = root.join(installed);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "existing").unwrap();
            assert!(
                target
                    .install(&manager, 1, &archive, "Fixture mod".into(), "1.0".into(), || false)
                    .is_err()
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), "existing");
            fs::remove_file(&path).unwrap();
            target
                .install(&manager, 1, &archive, "Fixture mod".into(), "1.0".into(), || false)
                .unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "payload");
            assert_eq!(target.profile(&manager).unwrap().installed[0].id, "nexus:1");
            manager.uninstall_nexus(&game, "nexus:1").unwrap();
            assert!(!path.exists());
            assert!(target.profile(&manager).unwrap().installed.is_empty());
        }
    }

    /// A Steam library with the game and an initialized Proton prefix.
    fn steam_layout(workspace: &Path, appid: &str, folder: &str) -> (PathBuf, PathBuf) {
        let apps = workspace.join("library/steamapps");
        let root = apps.join("common").join(folder);
        fs::create_dir_all(&root).unwrap();
        let user = apps.join(format!("compatdata/{appid}/pfx/drive_c/users/steamuser"));
        fs::create_dir_all(&user).unwrap();
        (root, user)
    }

    #[test]
    fn automatic_dependencies_leave_with_the_last_mod_that_needs_them() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let (root, _) = steam_layout(workspace, "1091500", "Cyberpunk 2077");
        fs::create_dir_all(root.join("archive/pc/mod")).unwrap();
        fs::create_dir_all(root.join("bin/x64")).unwrap();
        let cyberpunk = game("steam", "1091500", &root);
        let target = Target::resolve(&cyberpunk).unwrap();
        let package = |id: &str, automatic: bool| InstalledMod {
            id: id.into(),
            name: id.into(),
            owner: String::new(),
            version: "1".into(),
            enabled: true,
            local: false,
            dependencies: Vec::new(),
            automatic,
            hexium: false,
        };
        for (id, automatic) in [
            ("modworkshop:1", false),
            ("modworkshop:2", false),
            ("modworkshop:9", true),
        ] {
            let archive = workspace.join(format!("{}.zip", id.replace(':', "-")));
            write_archive(&archive, &[(&format!("archive/pc/mod/{}.archive", id.replace(':', "-")), "a")]);
            target
                .install_package(&manager, package(id, automatic), None, None, &archive, || false)
                .unwrap();
        }
        for id in ["modworkshop:1", "modworkshop:2"] {
            target
                .set_dependencies(&manager, id, vec!["modworkshop:9".into()])
                .unwrap();
        }
        let installed = |manager: &Manager| -> Vec<String> {
            manager.modde_profile(&cyberpunk).unwrap().unwrap().installed.into_iter().map(|m| m.id).collect()
        };
        // Still needed by the second mod.
        manager.uninstall_modde(&cyberpunk, "modworkshop:1").unwrap();
        assert_eq!(installed(&manager).len(), 2);
        assert!(root.join("archive/pc/mod/modworkshop-9.archive").exists());
        // The dependency cannot be removed while a mod needs it.
        assert!(manager.uninstall_modde(&cyberpunk, "modworkshop:9").is_err());
        manager.uninstall_modde(&cyberpunk, "modworkshop:2").unwrap();
        assert!(installed(&manager).is_empty());
        assert!(!root.join("archive/pc/mod/modworkshop-9.archive").exists());
    }

    #[test]
    fn fomod_archives_ask_for_options_and_updates_reuse_them() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let (root, user) = steam_layout(workspace, "489830", "Skyrim Special Edition");
        fs::create_dir_all(root.join("Data")).unwrap();
        let list_dir = user.join("AppData/Local/Skyrim Special Edition");
        fs::create_dir_all(&list_dir).unwrap();
        let skyrim = game("steam", "489830", &root);
        let source = workspace.join("source/Fixture Textures");
        fomod::tests::fixture(&source);
        let archive = workspace.join("fixture.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        let mut pending = vec![source.clone()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                if entry.path().is_dir() {
                    pending.push(entry.path());
                    continue;
                }
                let name = entry.path().strip_prefix(source.parent().unwrap()).unwrap().to_string_lossy().into_owned();
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(&fs::read(entry.path()).unwrap()).unwrap();
            }
        }
        zip.finish().unwrap();

        let error = manager.import_local_modde(&skyrim, &archive).unwrap_err();
        let session = fomod::pending(&error).expect("install options").to_owned();
        assert!(manager.modde_profile(&skyrim).unwrap().unwrap().installed.is_empty());
        let mut wizard = manager.install_options(&skyrim, &session).unwrap();
        assert_eq!(wizard.title, "Fixture Textures");
        wizard.toggle(0, 0, 0);
        let profile = manager
            .install_with_options(&skyrim, &session, &wizard.choices())
            .unwrap();
        assert_eq!(fs::read_to_string(root.join("Data/textures/rock.dds")).unwrap(), "1k");
        assert_eq!(fs::read_to_string(root.join("Data/Plugin.esp")).unwrap(), "core");
        assert!(!root.join("Data/Loader.esp").exists());
        assert_eq!(fs::read_to_string(list_dir.join("Plugins.txt")).unwrap(), "*Plugin.esp\n");
        assert!(manager.install_with_options(&skyrim, &session, &wizard.choices()).is_err());

        // An update installs with the same choices instead of asking again.
        let target = Target::resolve(&skyrim).unwrap();
        target
            .replace_package(&manager, profile.installed[0].clone(), None, None, &archive, || false)
            .unwrap();
        assert_eq!(fs::read_to_string(root.join("Data/textures/rock.dds")).unwrap(), "1k");
    }

    #[test]
    fn bethesda_plugins_are_enabled_after_install_and_removed_after_uninstall() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let (root, user) = steam_layout(workspace, "489830", "Skyrim Special Edition");
        fs::create_dir_all(root.join("Data")).unwrap();
        let list_dir = user.join("AppData/Local/Skyrim Special Edition");
        fs::create_dir_all(&list_dir).unwrap();
        let list = list_dir.join("plugins.txt");
        fs::write(&list, "# game header\r\n*UserMod.esp\r\n").unwrap();
        let skyrim = game("steam", "489830", &root);
        let archive = workspace.join("fixture.zip");
        write_archive(
            &archive,
            &[("Data/Fixture.esp", "plugin"), ("Data/Fixture - Textures.bsa", "bsa")],
        );
        manager.import_local_modde(&skyrim, &archive).unwrap();
        assert_eq!(
            fs::read_to_string(&list).unwrap(),
            "# game header\r\n*UserMod.esp\r\n*Fixture.esp\r\n"
        );
        // The game's own list keeps its name; no second list is created.
        assert_eq!(fs::read_dir(&list_dir).unwrap().count(), 1);
        let id = manager.modde_profile(&skyrim).unwrap().unwrap().installed[0].id.clone();
        manager.uninstall_modde(&skyrim, &id).unwrap();
        assert_eq!(
            fs::read_to_string(&list).unwrap(),
            "# game header\r\n*UserMod.esp\r\n"
        );
        let snapshot = manager.nexus_snapshot(&skyrim, false).unwrap().unwrap();
        assert!(snapshot.warnings.is_empty(), "{:?}", snapshot.warnings);
    }

    #[test]
    fn missing_proton_profile_is_reported_and_healed_on_the_next_launch() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let apps = workspace.join("library/steamapps");
        let root = apps.join("common/Starfield");
        fs::create_dir_all(root.join("Data")).unwrap();
        let starfield = game("steam", "1716740", &root);
        let archive = workspace.join("fixture.zip");
        write_archive(&archive, &[("Data/Fixture.esm", "plugin")]);
        manager.import_local_modde(&starfield, &archive).unwrap();
        let snapshot = manager.nexus_snapshot(&starfield, false).unwrap().unwrap();
        assert!(
            snapshot.warnings.iter().any(|w| w.starts_with("Mod activation:")),
            "{:?}",
            snapshot.warnings
        );
        // Steam creates the prefix on the first run; the next launch finishes the job.
        let user = apps.join("compatdata/1716740/pfx/drive_c/users/steamuser");
        fs::create_dir_all(&user).unwrap();
        manager.activate_modde(&starfield);
        assert_eq!(
            fs::read_to_string(user.join("AppData/Local/Starfield/Plugins.txt")).unwrap(),
            "*Fixture.esm\n"
        );
        assert_eq!(
            fs::read_to_string(user.join("Documents/My Games/Starfield/StarfieldCustom.ini"))
                .unwrap(),
            "[Archive]\nbInvalidateOlderFiles=1\nsResourceDataDirsFinal=\n"
        );
        let snapshot = manager.nexus_snapshot(&starfield, false).unwrap().unwrap();
        assert!(snapshot.warnings.is_empty(), "{:?}", snapshot.warnings);
    }

    #[test]
    fn fallout4_enables_file_selection_and_loose_files() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let (root, user) = steam_layout(workspace, "377160", "Fallout 4");
        fs::create_dir_all(root.join("Data")).unwrap();
        let games = user.join("Documents/My Games/Fallout4");
        fs::create_dir_all(&games).unwrap();
        fs::write(
            games.join("Fallout4Prefs.ini"),
            "[Display]\r\niSize H=1080\r\n[Launcher]\r\nbEnableFileSelection=0\r\n",
        )
        .unwrap();
        fs::write(games.join("Fallout4Custom.ini"), "[Archive]\nbInvalidateOlderFiles=0\n").unwrap();
        let fallout = game("steam", "377160", &root);
        let archive = workspace.join("fixture.zip");
        write_archive(&archive, &[("Data/Fixture.esp", "plugin")]);
        manager.import_local_modde(&fallout, &archive).unwrap();
        assert_eq!(
            fs::read_to_string(games.join("Fallout4Prefs.ini")).unwrap(),
            "[Display]\r\niSize H=1080\r\n[Launcher]\r\nbEnableFileSelection=1\r\n"
        );
        // A value the user chose is kept; a missing one is filled in.
        assert_eq!(
            fs::read_to_string(games.join("Fallout4Custom.ini")).unwrap(),
            "[Archive]\nbInvalidateOlderFiles=0\nsResourceDataDirsFinal=\n"
        );
        assert_eq!(
            fs::read_to_string(user.join("AppData/Local/Fallout4/Plugins.txt")).unwrap(),
            "*Fixture.esp\n"
        );
    }

    #[test]
    fn baldurs_gate_3_installs_into_its_prefix_and_registers_the_module() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        let (root, user) = steam_layout(workspace, "1086940", "Baldurs Gate 3");
        fs::create_dir_all(root.join("bin")).unwrap();
        let bg3 = game("steam", "1086940", &root);
        let target = Target::resolve(&bg3).unwrap();
        let data = user.join("AppData/Local/Larian Studios/Baldur's Gate 3");
        assert_eq!(target.root, data);
        assert_eq!(target.install, root.canonicalize().unwrap());
        let pak = workspace.join("Fixture.pak");
        crate::mods::activation::tests::write_pak(
            &pak,
            "FixtureFolder",
            "55555555-5555-5555-5555-555555555555",
            true,
        );
        let archive = workspace.join("fixture.zip");
        {
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            zip.start_file("Fixture.pak", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&fs::read(&pak).unwrap()).unwrap();
            zip.finish().unwrap();
        }
        manager.import_local_modde(&bg3, &archive).unwrap();
        assert!(data.join("Mods/Fixture.pak").is_file());
        let settings = data.join("PlayerProfiles/Public/modsettings.lsx");
        let text = fs::read_to_string(&settings).unwrap();
        assert!(text.contains("GustavX"), "{text}");
        assert!(text.contains("55555555-5555-5555-5555-555555555555"), "{text}");
        assert!(text.contains(r#"value="FixtureFolder""#), "{text}");
        let id = manager.modde_profile(&bg3).unwrap().unwrap().installed[0].id.clone();
        manager.uninstall_modde(&bg3, &id).unwrap();
        assert!(!data.join("Mods/Fixture.pak").exists());
        let text = fs::read_to_string(&settings).unwrap();
        assert!(!text.contains("55555555"), "{text}");
        assert!(text.contains("GustavX"), "{text}");
    }

    #[test]
    fn modde_supports_multi_provider_packages_updates_local_import_and_redmod() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        manager.disable_overlay_for_test();
        let root = workspace.join("cyberpunk");
        fs::create_dir_all(root.join("archive/pc/mod")).unwrap();
        let cp = game("steam", "1091500", &root);
        let target = Target::resolve(&cp).unwrap();

        // 1. Install a GameBanana archive with version & revision metadata
        let v1 = workspace.join("gb-v1.zip");
        write_archive(&v1, &[("archive/pc/mod/cool.archive", "v1")]);
        let pkg_v1 = InstalledMod {
            id: "gamebanana:mods:42".into(),
            name: "Cool Car".into(),
            owner: "Modder".into(),
            version: "1.0".into(),
            enabled: true,
            local: false,
            dependencies: Vec::new(),
            automatic: false,
            hexium: false,
        };
        target
            .install_package(&manager, pkg_v1, Some(100), Some("rev1".into()), &v1, || false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("archive/pc/mod/cool.archive")).unwrap(),
            "v1"
        );
        let profile = manager.modde_profile(&cp).unwrap().unwrap();
        assert_eq!(profile.installed[0].id, "gamebanana:mods:42");
        assert_eq!(profile.installed[0].version, "1.0");
        assert_eq!(profile.installed[0].owner, "Modder");

        // 2. Replace/update in place to v2
        let v2 = workspace.join("gb-v2.zip");
        write_archive(&v2, &[("archive/pc/mod/cool.archive", "v2")]);
        let pkg_v2 = InstalledMod {
            id: "gamebanana:mods:42".into(),
            name: "Cool Car".into(),
            owner: "Modder".into(),
            version: "2.0".into(),
            enabled: true,
            local: false,
            dependencies: Vec::new(),
            automatic: false,
            hexium: false,
        };
        target
            .replace_package(&manager, pkg_v2, Some(101), Some("rev2".into()), &v2, || false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("archive/pc/mod/cool.archive")).unwrap(),
            "v2"
        );
        assert_eq!(
            manager.modde_profile(&cp).unwrap().unwrap().installed[0].version,
            "2.0"
        );
        manager.uninstall_modde(&cp, "gamebanana:mods:42").unwrap();
        assert!(!root.join("archive/pc/mod/cool.archive").exists());

        // 3. Local archive import with REDmod layout
        let redmod = workspace.join("my_redmod.zip");
        write_archive(
            &redmod,
            &[
                ("info.json", r#"{"name":"MyRedMod","version":"1.0"}"#),
                ("archives/my.archive", "redmod-data"),
            ],
        );
        let profile = manager.import_local_modde(&cp, &redmod).unwrap();
        assert_eq!(profile.installed.len(), 1);
        assert!(profile.installed[0].local);
        let local_id = profile.installed[0].id.clone();
        assert!(local_id.starts_with("local:"));
        manager.uninstall_modde(&cp, &local_id).unwrap();
        assert!(manager.modde_profile(&cp).unwrap().unwrap().installed.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn overlay_mode_keeps_game_vanilla_supports_conflicts_reordering_plugins_and_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        let mut manager = Manager::new(&workspace.join("data"), &workspace.join("cache"));
        manager.leases = workspace.join("leases");
        if !manager.overlay_enabled() {
            return;
        }
        let (root, _user) = steam_layout(workspace, "489830", "Skyrim Special Edition");
        fs::create_dir_all(root.join("Data")).unwrap();
        fs::write(root.join("SkyrimSE.exe"), b"MZ").unwrap();
        let skyrim = game("steam", "489830", &root);

        let mod_a = workspace.join("mod_a.zip");
        write_archive(
            &mod_a,
            &[
                ("Data/Shared.dds", "a"),
                ("Data/ModA.esp", "esp-a"),
            ],
        );
        let mod_b = workspace.join("mod_b.zip");
        write_archive(
            &mod_b,
            &[
                ("data/shared.dds", "b"),
                ("Data/MasterB.esm", "esm-b"),
            ],
        );

        let p1 = manager.import_local_modde(&skyrim, &mod_a).unwrap();
        let id_a = p1.installed[0].id.clone();
        let p2 = manager.import_local_modde(&skyrim, &mod_b).unwrap();
        assert_eq!(p2.installed.len(), 2);
        let id_b = p2
            .installed
            .iter()
            .find(|m| m.id != id_a)
            .unwrap()
            .id
            .clone();

        // Game folder stays completely vanilla!
        assert!(!root.join("Data/Shared.dds").exists());
        assert!(!root.join("Data/ModA.esp").exists());
        assert!(!root.join("Data/MasterB.esm").exists());

        // Conflicts show B overrides A on Data/Shared.dds.
        let conflicts = manager.mod_conflicts(&skyrim);
        assert_eq!(conflicts.per_mod[&id_b].winning_files, 1);
        assert_eq!(conflicts.per_mod[&id_a].losing_files, 1);

        // Reorder B before A: now A wins!
        let reordered = manager.move_mod(&skyrim, &id_b, -1).unwrap().unwrap();
        assert_eq!(reordered.installed[0].id, id_b);
        assert_eq!(reordered.installed[1].id, id_a);
        let conflicts_after = manager.mod_conflicts(&skyrim);
        assert_eq!(conflicts_after.per_mod[&id_a].winning_files, 1);
        assert_eq!(conflicts_after.per_mod[&id_b].losing_files, 1);

        // Bethesda plugins list has master first, supports toggle & reorder.
        let plugins = manager.bethesda_plugins(&skyrim);
        assert_eq!(plugins.len(), 2);
        assert_eq!(plugins[0].name, "MasterB.esm");
        assert!(plugins[0].master);
        assert_eq!(plugins[1].name, "ModA.esp");
        let toggled = manager
            .set_bethesda_plugin_enabled(&skyrim, "ModA.esp", false)
            .unwrap();
        assert!(!toggled.iter().find(|p| p.name == "ModA.esp").unwrap().enabled);

        // Overwrite folder summary + promotion into a new mod at the end of load order.
        let ov_dir = manager.overwrite_dir(&skyrim).unwrap();
        fs::create_dir_all(ov_dir.join("Data")).unwrap();
        fs::write(ov_dir.join("Data/Generated.ini"), "ok").unwrap();
        assert_eq!(manager.overwrite_summary(&skyrim).files, 1);
        let promoted = manager
            .promote_overwrite_to_mod(&skyrim, "Generated Config")
            .unwrap();
        assert_eq!(promoted.installed.len(), 3);
        assert_eq!(promoted.installed.last().unwrap().name, "Generated Config");
        assert!(manager.overwrite_summary(&skyrim).is_empty());
    }
}
