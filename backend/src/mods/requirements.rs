//! Required mods for Modde installs from GameBanana, ModWorkshop and Hexium.
//! Each source lists requirements in its mod details; the ones Raesir can
//! install are added as automatic dependencies and removed again with the
//! last mod that needs them.
use super::*;
use super::{fomod, modde::Target};
use crate::details::ModCompatibilityKind;
use std::collections::{BTreeMap, HashSet, VecDeque};

/// Upper bound on dependencies installed for one request.
const MAX_INSTALLS: usize = 20;

/// Requirements that could not be installed, by the mod that needs them.
#[derive(Default, Deserialize, Serialize)]
struct Problems(BTreeMap<String, Vec<String>>);

fn problems_path(target: &Target, manager: &Manager) -> PathBuf {
    let receipts = target.receipt_dir(manager);
    let name = receipts
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    receipts.with_file_name(format!("{name}.requirements.json"))
}

fn read(path: &Path) -> Problems {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn update(target: &Target, manager: &Manager, change: impl FnOnce(&mut Problems)) {
    let path = problems_path(target, manager);
    let mut problems = read(&path);
    change(&mut problems);
    let result = if problems.0.is_empty() {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    } else {
        crate::storage::write_json(&path, &problems)
    };
    if let Err(error) = result {
        eprintln!("Could not save mod requirement problems: {error}");
    }
}

/// Requirements that are still missing, for the mods page.
pub(super) fn warnings(target: &Target, manager: &Manager) -> Vec<String> {
    let installed: HashSet<String> = target
        .receipts(manager)
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.package.id)
        .collect();
    read(&problems_path(target, manager))
        .0
        .into_iter()
        .filter(|(id, _)| installed.contains(id))
        .flat_map(|(_, problems)| problems)
        .collect()
}

pub(super) fn forget(target: &Target, manager: &Manager, package: &str) {
    update(target, manager, |problems| {
        problems.0.remove(package);
    });
}

/// Package IDs Raesir can download for a Modde game.
fn installable(id: &str) -> bool {
    id.starts_with("gamebanana:")
        || id.starts_with("modworkshop:")
        || matches!(hexium::parse_id(id), Some((Some(_), _)))
}

impl Manager {
    /// Install the required mods listed for `package` and, in turn, theirs.
    /// Problems are kept for the mods page instead of failing the install.
    pub(super) fn install_modde_requirements(
        &self,
        game: &LibraryGame,
        target: &Target,
        package: &str,
    ) {
        if crate::http::network_disabled() {
            return;
        }
        let mut queue = VecDeque::from([package.to_owned()]);
        let mut seen = HashSet::from([package.to_owned()]);
        let mut installs = 0;
        while let Some(id) = queue.pop_front() {
            let Ok(details) = self.details(game, &id) else {
                continue;
            };
            let installed: HashSet<String> = target
                .receipts(self)
                .unwrap_or_default()
                .into_iter()
                .map(|r| r.package.id)
                .collect();
            let required = details
                .mod_metadata
                .map(|m| m.compatibility)
                .unwrap_or_default()
                .into_iter()
                .filter(|group| group.kind == ModCompatibilityKind::Required)
                .flat_map(|group| group.items);
            let mut dependencies = Vec::new();
            let mut problems = Vec::new();
            for item in required {
                let Some(dependency) = item.mod_id.filter(|id| installable(id)) else {
                    continue;
                };
                dependencies.push(dependency.clone());
                if !seen.insert(dependency.clone()) || installed.contains(&dependency) {
                    continue;
                }
                if installs == MAX_INSTALLS {
                    problems.push(format!(
                        "{} needs {}. Install it from its page.",
                        details.title, item.name
                    ));
                    continue;
                }
                installs += 1;
                match self.install_modde_dependency(game, target, &dependency) {
                    Ok(()) => queue.push_back(dependency),
                    Err(error) => {
                        let reason = if let Some(session) = fomod::pending(&error) {
                            self.discard_install_options(session);
                            "it has install options".to_owned()
                        } else {
                            error
                        };
                        problems.push(format!(
                            "{} needs {}, which could not be installed: {reason}",
                            details.title, item.name
                        ));
                    }
                }
            }
            if let Err(error) = target.set_dependencies(self, &id, dependencies) {
                eprintln!("Could not record mod dependencies: {error}");
            }
            update(target, self, |all| {
                if problems.is_empty() {
                    all.0.remove(&id);
                } else {
                    all.0.insert(id.clone(), problems);
                }
            });
        }
    }

    fn install_modde_dependency(
        &self,
        game: &LibraryGame,
        target: &Target,
        package: &str,
    ) -> Result<(), String> {
        let (mut installed, file, revision, archive) =
            self.modde_download(game, package, || false)?;
        installed.automatic = true;
        target.install_package(self, installed, file, revision, archive.path(), || false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sources_raesir_can_download_are_installed() {
        assert!(installable("gamebanana:mods:12"));
        assert!(installable("modworkshop:14924"));
        assert!(installable("hexium:cyberpunk-2077:Owner-Name"));
        assert!(!installable("hexium:Owner-Name"));
        assert!(!installable("nexus:12"));
        assert!(!installable("Owner-Name"));
    }
}
