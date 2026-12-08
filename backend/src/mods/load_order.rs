//! Persistent mod load order and case-insensitive file-level conflict analysis.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadOrderState {
    /// Mod IDs ordered from lowest priority (first) to highest priority (last).
    #[serde(default)]
    pub order: Vec<String>,
    /// Mod IDs explicitly disabled by the user (kept installed, excluded from overlay/conflicts).
    #[serde(default)]
    pub disabled: BTreeSet<String>,
    /// When a script extender is detected, whether to launch through it (`None` = true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_script_extender: Option<bool>,
}

impl LoadOrderState {
    pub fn read(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        crate::storage::write_json(path, self)
    }

    /// Synchronizes `order` with the current set of installed IDs, preserving
    /// relative order of existing entries and appending new mods at the end.
    pub fn sync_ids(&mut self, installed_ids: &[String]) {
        let present: BTreeSet<&str> = installed_ids.iter().map(String::as_str).collect();
        self.order.retain(|id| present.contains(id.as_str()));
        self.disabled.retain(|id| present.contains(id.as_str()));
        for id in installed_ids {
            if !self.order.iter().any(|existing| existing == id) {
                self.order.push(id.clone());
            }
        }
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_owned());
        }
    }

    /// Moves `id` to `target_index` (clamped to bounds). Returns `true` if order changed.
    pub fn move_to(&mut self, id: &str, target_index: usize) -> bool {
        let Some(from) = self.order.iter().position(|existing| existing == id) else {
            return false;
        };
        let to = target_index.min(self.order.len().saturating_sub(1));
        if from == to {
            return false;
        }
        let item = self.order.remove(from);
        self.order.insert(to, item);
        true
    }

    /// Moves `id` by `delta` (`-1` = earlier/lower priority, `+1` = later/higher priority).
    pub fn move_by(&mut self, id: &str, delta: isize) -> bool {
        let Some(from) = self.order.iter().position(|existing| existing == id) else {
            return false;
        };
        let target = from.saturating_add_signed(delta);
        self.move_to(id, target)
    }

    pub fn use_script_extender(&self) -> bool {
        self.use_script_extender.unwrap_or(true)
    }
}

/// Input describing one enabled mod's files (relative paths, `/`-separated).
#[derive(Clone, Debug)]
pub struct ModFileSet {
    pub id: String,
    pub name: String,
    pub files: Vec<String>,
}

/// One conflicting file path with its winning mod and all overridden mods.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileConflict {
    pub path: String,
    pub winner_id: String,
    pub winner_name: String,
    /// Overridden mods ordered from lowest to highest priority (`(id, name)`).
    pub losers: Vec<(String, String)>,
}

/// Conflict summary for a single enabled mod.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModConflicts {
    /// Mods this mod wins files from: `(other_id, other_name, file_count)`, most files first.
    pub overrides: Vec<(String, String, usize)>,
    /// Mods that win files from this mod: `(other_id, other_name, file_count)`, most files first.
    pub overridden_by: Vec<(String, String, usize)>,
    /// Number of distinct files this mod wins over at least one earlier mod.
    pub winning_files: usize,
    /// Number of distinct files of this mod overwritten by a later mod.
    pub losing_files: usize,
    /// Every file of this mod is overwritten by a later mod.
    pub fully_overridden: bool,
    /// Exact conflicting files involving this mod (winning or losing).
    pub files: Vec<FileConflict>,
}

impl ModConflicts {
    pub fn has_conflicts(&self) -> bool {
        !self.overrides.is_empty() || !self.overridden_by.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictReport {
    pub per_mod: HashMap<String, ModConflicts>,
}

/// Computes file-level conflicts across enabled mods ordered from lowest to
/// highest priority (later mod wins). Paths are compared case-insensitively.
pub fn compute_conflicts(mods: &[ModFileSet]) -> ConflictReport {
    // Lowercase normalized path -> list of (mod index, spelled path) in load order.
    let mut owners: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let mut unique_counts = vec![0usize; mods.len()];

    for (idx, m) in mods.iter().enumerate() {
        let mut seen_in_mod = BTreeSet::new();
        for raw in &m.files {
            let normalized = raw.replace('\\', "/");
            let key = normalized.to_ascii_lowercase();
            if seen_in_mod.insert(key.clone()) {
                unique_counts[idx] += 1;
                owners.entry(key).or_default().push((idx, normalized));
            }
        }
    }

    let mut over: Vec<HashMap<usize, usize>> = vec![HashMap::new(); mods.len()];
    let mut under: Vec<HashMap<usize, usize>> = vec![HashMap::new(); mods.len()];
    let mut winning_files = vec![0usize; mods.len()];
    let mut losing_files = vec![0usize; mods.len()];
    let mut mod_file_conflicts: Vec<Vec<FileConflict>> = vec![Vec::new(); mods.len()];

    for entries in owners.values().filter(|list| list.len() > 1) {
        let (winner_idx, winner_path) = entries.last().expect("non-empty conflict list");
        let losers: Vec<(String, String)> = entries[..entries.len() - 1]
            .iter()
            .map(|(idx, _)| (mods[*idx].id.clone(), mods[*idx].name.clone()))
            .collect();
        let detail = FileConflict {
            path: winner_path.clone(),
            winner_id: mods[*winner_idx].id.clone(),
            winner_name: mods[*winner_idx].name.clone(),
            losers,
        };
        winning_files[*winner_idx] += 1;
        for (pos, (mod_idx, _)) in entries.iter().enumerate() {
            mod_file_conflicts[*mod_idx].push(detail.clone());
            if pos + 1 < entries.len() {
                losing_files[*mod_idx] += 1;
            }
            for (lower_idx, _) in &entries[..pos] {
                *over[*mod_idx].entry(*lower_idx).or_default() += 1;
                *under[*lower_idx].entry(*mod_idx).or_default() += 1;
            }
        }
    }

    let format_peers = |map: &HashMap<usize, usize>| -> Vec<(String, String, usize)> {
        let mut out: Vec<(String, String, usize)> = map
            .iter()
            .map(|(&idx, &count)| (mods[idx].id.clone(), mods[idx].name.clone(), count))
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        out
    };

    let mut per_mod = HashMap::with_capacity(mods.len());
    for (idx, m) in mods.iter().enumerate() {
        let mut files = std::mem::take(&mut mod_file_conflicts[idx]);
        files.sort_by(|a, b| a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase()));
        per_mod.insert(
            m.id.clone(),
            ModConflicts {
                overrides: format_peers(&over[idx]),
                overridden_by: format_peers(&under[idx]),
                winning_files: winning_files[idx],
                losing_files: losing_files[idx],
                fully_overridden: unique_counts[idx] > 0 && losing_files[idx] == unique_counts[idx],
                files,
            },
        );
    }

    ConflictReport { per_mod }
}

/// Collects relative file paths under `layer_dir` for conflict computation.
pub fn collect_layer_files(layer_dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    super::overlay::walk_files(layer_dir, &mut |rel, _| {
        files.push(rel.to_owned());
    });
    files
}

/// Helper to build `order.json` path beside a Modde receipt directory.
pub fn modde_order_path(receipt_dir: &Path) -> PathBuf {
    let name = receipt_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    receipt_dir.with_file_name(format!("{name}.order.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mod_set(id: &str, name: &str, files: &[&str]) -> ModFileSet {
        ModFileSet {
            id: id.into(),
            name: name.into(),
            files: files.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn later_mod_wins_conflicts_ignoring_case_and_tracks_winners_and_losers() {
        let report = compute_conflicts(&[
            mod_set(
                "a",
                "Base Textures",
                &["Data/x.esp", "Data/Textures/t.dds", "Data/only-a.txt"],
            ),
            mod_set("b", "HD Patch", &["data/textures/T.DDS", "Data/x.esp"]),
            mod_set("c", "Final Override", &["Data/x.esp"]),
        ]);
        assert_eq!(report.per_mod.len(), 3);

        let a = &report.per_mod["a"];
        assert!(a.overrides.is_empty());
        assert_eq!(a.overridden_by.len(), 2);
        assert_eq!(a.losing_files, 2);
        assert_eq!(a.winning_files, 0);
        assert!(!a.fully_overridden);

        let b = &report.per_mod["b"];
        assert_eq!(b.overrides, vec![("a".into(), "Base Textures".into(), 2)]);
        assert_eq!(
            b.overridden_by,
            vec![("c".into(), "Final Override".into(), 1)]
        );
        assert_eq!(b.winning_files, 1);
        assert_eq!(b.losing_files, 1);

        let c = &report.per_mod["c"];
        assert_eq!(c.winning_files, 1);
        assert!(c.overridden_by.is_empty());
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].path, "Data/x.esp");
        assert_eq!(c.files[0].winner_id, "c");
        assert_eq!(
            c.files[0].losers,
            vec![
                ("a".into(), "Base Textures".into()),
                ("b".into(), "HD Patch".into())
            ]
        );
    }

    #[test]
    fn fully_overridden_mod_is_flagged() {
        let report = compute_conflicts(&[
            mod_set("a", "A", &["f1.dds", "sub/f2.dds"]),
            mod_set("b", "B", &["F1.DDS", "SUB/F2.DDS", "extra.dds"]),
            mod_set("empty", "Empty", &[]),
        ]);
        assert!(report.per_mod["a"].fully_overridden);
        assert!(!report.per_mod["b"].fully_overridden);
        assert!(!report.per_mod["empty"].fully_overridden);
    }

    #[test]
    fn load_order_sync_reorder_and_enable_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.json");
        let mut state = LoadOrderState::default();
        state.sync_ids(&["a".into(), "b".into(), "c".into()]);
        assert_eq!(state.order, ["a", "b", "c"]);

        assert!(state.move_by("c", -1));
        assert_eq!(state.order, ["a", "c", "b"]);
        assert!(state.move_to("b", 0));
        assert_eq!(state.order, ["b", "a", "c"]);
        assert!(!state.move_by("b", -1));

        state.set_enabled("a", false);
        assert!(!state.is_enabled("a"));
        state.use_script_extender = Some(false);
        state.write(&path).unwrap();

        let mut loaded = LoadOrderState::read(&path);
        assert_eq!(loaded.order, ["b", "a", "c"]);
        assert!(!loaded.is_enabled("a"));
        assert!(!loaded.use_script_extender());

        loaded.sync_ids(&["b".into(), "c".into(), "d".into()]);
        assert_eq!(loaded.order, ["b", "c", "d"]);
        assert!(loaded.disabled.is_empty());
    }
}
