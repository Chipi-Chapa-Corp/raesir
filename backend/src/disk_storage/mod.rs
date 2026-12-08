pub mod clean;
pub mod disks;

use crate::{
    discovery,
    model::{Os, Report},
    platform,
};
use disks::{Disk, Mount};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const STEAM_TOOL_APPIDS: [u32; 16] = [
    228980,  // Steamworks Common Redistributables
    1070560, // Steam Linux Runtime 1.0 (scout)
    1391110, // Steam Linux Runtime 2.0 (soldier)
    1628350, // Steam Linux Runtime 3.0 (sniper)
    1493710, // Proton Experimental
    1887720, // Proton 7.0
    2348590, // Proton 8.0
    2805730, // Proton 9.0
    3658110, // Proton 10.0
    1580130, // Proton 6.3
    1420170, // Proton 5.13
    1245040, // Proton 5.0
    1113280, // Proton 4.11
    1054830, // Proton 4.2
    961940,  // Proton 3.16
    2180100, // Proton Hotfix
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Game { key: String, store: String },
    WinePrefix { client: String, orphaned: bool },
    SteamCompatData { appid: u32, orphaned: bool },
    SteamShaderCache { appid: u32, orphaned: bool },
    Cache { name: String },
    Leftover,
}

impl ItemKind {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::Game { store, .. } => match store.as_str() {
                "steam" => "Steam",
                "epic" => "Epic",
                "epic_v2" => "Epic v2",
                "ea" => "EA",
                "ubisoft" => "Ubisoft",
                "xbox" => "Xbox",
                "wargaming" => "Wargaming",
                _ => "Game",
            },
            Self::WinePrefix { orphaned: true, .. } => "Orphan prefix",
            Self::WinePrefix { .. } => "Wine prefix",
            Self::SteamCompatData { orphaned: true, .. } => "Leftover prefix",
            Self::SteamCompatData { .. } => "Proton prefix",
            Self::SteamShaderCache { orphaned: true, .. } => "Leftover shaders",
            Self::SteamShaderCache { .. } => "Shader cache",
            Self::Cache { .. } => "Cache",
            Self::Leftover => "Leftover",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageItem {
    pub title: String,
    pub subtitle: String,
    pub kind: ItemKind,
    pub path: PathBuf,
    pub disk: Option<usize>,
    pub size: u64,
    pub removable: bool,
    pub goes_to_trash: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageInventory {
    pub disks: Vec<Disk>,
    pub items: Vec<StorageItem>,
    pub total_reclaimable: u64,
    pub leftover_count: usize,
}

pub fn scan(data_dir: &Path, cache_dir: &Path, report: Option<&Report>) -> StorageInventory {
    let mounts = disks::mounts();
    let prefixes = report.map(discovery::prefixes).unwrap_or_default();
    scan_with_inputs(data_dir, cache_dir, report, &mounts, &prefixes)
}

pub fn scan_with_inputs(
    data_dir: &Path,
    cache_dir: &Path,
    report: Option<&Report>,
    mounts: &[Mount],
    prefixes: &[discovery::Location],
) -> StorageInventory {
    let mut disks = Vec::new();
    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut installed_steam_appids = HashSet::new();
    let mut installed_paths = Vec::new();

    if let Some(report) = report {
        for game in &report.catalog {
            for install in &game.installations {
                if install.os != Os::host() || install.state != "installed" || install.path.is_empty()
                {
                    continue;
                }
                let path = PathBuf::from(&install.path);
                if game.store == "steam"
                    && let Ok(appid) = game.id.parse::<u32>()
                {
                    installed_steam_appids.insert(appid);
                }
                if !path.is_dir() || !seen_paths.insert(path.clone()) {
                    continue;
                }
                installed_paths.push(path.clone());
                let size = dir_size(&path);
                let disk = disks::locate(mounts, &path, &mut disks);
                items.push(StorageItem {
                    title: game.title.clone(),
                    subtitle: path.display().to_string(),
                    kind: ItemKind::Game {
                        key: game.key.clone(),
                        store: game.store.clone(),
                    },
                    path,
                    disk,
                    size,
                    removable: false,
                    goes_to_trash: false,
                });
            }
        }

        // Also scan steamapps manifests on disk so Steam tools/unlisted games are never treated as orphans.
        for lib in &report.libraries {
            if lib.os != Os::host() {
                continue;
            }
            let steamapps = PathBuf::from(&lib.path);
            if let Ok(entries) = fs::read_dir(&steamapps) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Some(id_str) = name
                        .strip_prefix("appmanifest_")
                        .and_then(|s| s.strip_suffix(".acf"))
                        && let Ok(appid) = id_str.parse::<u32>()
                    {
                        installed_steam_appids.insert(appid);
                    }
                }
            }
            scan_steam_subfolders(
                &steamapps.join("compatdata"),
                true,
                &installed_steam_appids,
                report,
                mounts,
                &mut disks,
                &mut items,
                &mut seen_paths,
            );
            scan_steam_subfolders(
                &steamapps.join("shadercache"),
                false,
                &installed_steam_appids,
                report,
                mounts,
                &mut disks,
                &mut items,
                &mut seen_paths,
            );
        }

        // Non-Steam Wine prefixes
        for prefix in prefixes {
            if !prefix.local || prefix.client == "Proton" {
                continue;
            }
            if !prefix.path.is_dir() || !seen_paths.insert(prefix.path.clone()) {
                continue;
            }
            let size = dir_size(&prefix.path);
            if size == 0 {
                continue;
            }
            let name = prefix
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Wine prefix".into());
            let is_shared_client = matches!(
                name.to_ascii_lowercase().as_str(),
                ".wine" | "default" | "ea-app" | "ubisoft-connect" | "epic-games-store"
            );
            let used_by_game = installed_paths
                .iter()
                .any(|p| p.starts_with(&prefix.path) || prefix.path.starts_with(p));
            let orphaned = !is_shared_client && !used_by_game && prefix.client == "Heroic";
            let disk = disks::locate(mounts, &prefix.path, &mut disks);
            items.push(StorageItem {
                title: format!("{name} ({})", prefix.client),
                subtitle: prefix.path.display().to_string(),
                kind: ItemKind::WinePrefix {
                    client: prefix.client.clone(),
                    orphaned,
                },
                path: prefix.path.clone(),
                disk,
                size,
                removable: orphaned,
                goes_to_trash: true,
            });
        }
    }

    // Rebuildable caches in Raesir's cache directory
    if cache_dir.is_dir()
        && let Ok(entries) = fs::read_dir(cache_dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if !seen_paths.insert(path.clone()) {
                continue;
            }
            let size = dir_size(&path);
            if size == 0 {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let disk = disks::locate(mounts, &path, &mut disks);
            items.push(StorageItem {
                title: format!("Raesir cache ({name})"),
                subtitle: path.display().to_string(),
                kind: ItemKind::Cache { name },
                path,
                disk,
                size,
                removable: true,
                goes_to_trash: false,
            });
        }
    }

    // Abandoned mod/download staging inside data_dir
    for (rel, label) in [
        ("mods/downloads", "Mod downloads cache"),
        ("mods/cache", "Mod metadata cache"),
        ("sync-mirror", "Sync mirror cache"),
    ] {
        let path = data_dir.join(rel);
        if path.is_dir() && seen_paths.insert(path.clone()) {
            let size = dir_size(&path);
            if size > 0 {
                let disk = disks::locate(mounts, &path, &mut disks);
                items.push(StorageItem {
                    title: label.into(),
                    subtitle: path.display().to_string(),
                    kind: ItemKind::Cache { name: rel.into() },
                    path,
                    disk,
                    size,
                    removable: true,
                    goes_to_trash: false,
                });
            }
        }
    }

    // Always include the disk holding data_dir if disks is still empty.
    if disks.is_empty() {
        disks::locate(mounts, data_dir, &mut disks);
    }

    items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.title.cmp(&b.title)));
    let total_reclaimable = items.iter().filter(|i| i.removable).map(|i| i.size).sum();
    let leftover_count = items.iter().filter(|i| i.removable).count();

    StorageInventory {
        disks,
        items,
        total_reclaimable,
        leftover_count,
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_steam_subfolders(
    root: &Path,
    is_compat: bool,
    installed_appids: &HashSet<u32>,
    report: &Report,
    mounts: &[Mount],
    disks: &mut Vec<Disk>,
    items: &mut Vec<StorageItem>,
    seen_paths: &mut HashSet<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || path.is_symlink() || !seen_paths.insert(path.clone()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(appid) = name.parse::<u32>() else {
            continue;
        };
        if appid == 0 || STEAM_TOOL_APPIDS.contains(&appid) {
            continue;
        }
        let size = dir_size(&path);
        if size == 0 {
            continue;
        }
        let orphaned = !installed_appids.contains(&appid);
        let game_title = report
            .catalog
            .iter()
            .find(|g| g.store == "steam" && g.id == name)
            .map(|g| g.title.as_str());
        let title = match (is_compat, game_title) {
            (true, Some(t)) => format!("{t} (Proton prefix)"),
            (true, None) => format!("Steam prefix {appid}"),
            (false, Some(t)) => format!("{t} (Shaders)"),
            (false, None) => format!("Steam shaders {appid}"),
        };
        let disk = disks::locate(mounts, &path, disks);
        items.push(StorageItem {
            title,
            subtitle: path.display().to_string(),
            kind: if is_compat {
                ItemKind::SteamCompatData { appid, orphaned }
            } else {
                ItemKind::SteamShaderCache { appid, orphaned }
            },
            path,
            disk,
            size,
            removable: orphaned,
            goes_to_trash: is_compat,
        });
    }
}

pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let entry_path = entry.path();
            let Ok(m) = fs::symlink_metadata(&entry_path) else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                stack.push(entry_path);
            } else if m.is_file() {
                #[cfg(unix)]
                let unique = seen.insert((m.dev(), m.ino()));
                #[cfg(not(unix))]
                let unique = true;
                if unique {
                    total = total.saturating_add(m.len());
                }
            }
        }
    }
    total
}

pub fn clean_all_leftovers(inventory: &StorageInventory) -> clean::CleanResult {
    let home = platform::home();
    clean::clean_leftovers(inventory, home.as_deref(), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Installation, Source};

    #[test]
    fn inventory_sorts_by_size_and_flags_steam_leftovers_and_caches() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let cache = dir.path().join("cache");
        let steamapps = dir.path().join("steam/steamapps");
        let game_dir = steamapps.join("common/Portal");
        let live_compat = steamapps.join("compatdata/400");
        let orphan_compat = steamapps.join("compatdata/99999");
        let orphan_shader = steamapps.join("shadercache/99999");
        let tool_compat = steamapps.join("compatdata/228980");

        for (p, len) in [
            (game_dir.join("game.bin"), 4000usize),
            (live_compat.join("pfx.dat"), 500),
            (orphan_compat.join("old.dat"), 1200),
            (orphan_shader.join("shader.bin"), 800),
            (tool_compat.join("redist.dat"), 2000),
            (cache.join("artwork/a.webp"), 300),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, vec![0u8; len]).unwrap();
        }
        fs::create_dir_all(&data).unwrap();
        fs::write(steamapps.join("appmanifest_400.acf"), "\"AppState\" {}").unwrap();

        let mut game = crate::catalog::entry(
            "steam",
            "400",
            "Portal",
            vec![Installation {
                library: steamapps.to_string_lossy().into_owned(),
                path: game_dir.to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "Steam",
        );
        game.in_library = true;

        let report = Report {
            host_os: Os::host(),
            games: vec![],
            libraries: vec![Source {
                path: steamapps.to_string_lossy().into_owned(),
                os: Os::host(),
            }],
            volumes: vec![],
            linux_systems: vec![],
            warnings: vec![],
            owned_account: None,
            owned_source: String::new(),
            epic: Default::default(),
            ea: Default::default(),
            catalog: vec![game],
            scanned_at: 0,
        };

        let inv = scan_with_inputs(&data, &cache, Some(&report), &[], &[]);
        assert_eq!(inv.items[0].title, "Portal");
        assert_eq!(inv.items[0].size, 4000);
        assert!(!inv.items[0].removable);

        // Steam tool appid 228980 must never appear as orphan.
        assert!(!inv.items.iter().any(|i| matches!(
            i.kind,
            ItemKind::SteamCompatData { appid: 228980, .. }
        )));
        // Live compatdata 400 is listed but not removable.
        let live = inv
            .items
            .iter()
            .find(|i| matches!(i.kind, ItemKind::SteamCompatData { appid: 400, .. }))
            .unwrap();
        assert!(!live.removable);
        // Orphan compatdata (1200) + orphan shader (800) + artwork cache (300) = 2300 reclaimable.
        assert_eq!(inv.leftover_count, 3);
        assert_eq!(inv.total_reclaimable, 2300);
    }
}
