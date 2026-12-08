use super::{ItemKind, StorageInventory, StorageItem};
use chrono::Local;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanResult {
    pub deleted_bytes: u64,
    pub trashed_bytes: u64,
    pub removed_count: usize,
    pub errors: Vec<String>,
}

impl CleanResult {
    pub fn total_freed(&self) -> u64 {
        self.deleted_bytes.saturating_add(self.trashed_bytes)
    }
}

pub fn check_safe_path(
    path: &Path,
    home: Option<&Path>,
    expected_parent: Option<&str>,
) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("Refusing relative path: {}", path.display()));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(format!("Refusing parent-traversal path: {}", path.display()));
    }
    let depth = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if depth < 3 {
        return Err(format!("Refusing shallow path: {}", path.display()));
    }
    if let Some(home) = home
        && home.starts_with(path)
    {
        return Err(format!("Refusing home or ancestor path: {}", path.display()));
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("Refusing symlink path: {}", path.display()));
    }
    if let Some(parent_name) = expected_parent
        && path
            .parent()
            .and_then(Path::file_name)
            .is_none_or(|n| n != parent_name)
    {
        return Err(format!(
            "Refusing {} (expected parent directory '{parent_name}')",
            path.display()
        ));
    }
    Ok(())
}

pub fn remove_item(
    item: &StorageItem,
    home: Option<&Path>,
    trash_override: Option<&Path>,
) -> Result<CleanResult, String> {
    if !item.removable {
        return Err(format!("{} cannot be removed from Storage Manager.", item.title));
    }
    let expected_parent = match &item.kind {
        ItemKind::SteamCompatData { .. } => Some("compatdata"),
        ItemKind::SteamShaderCache { .. } => Some("shadercache"),
        ItemKind::Game { .. } => {
            return Err(format!("Uninstall {} from the library instead.", item.title));
        }
        ItemKind::WinePrefix { orphaned: false, .. } => {
            return Err(format!("{} is still in use.", item.title));
        }
        ItemKind::WinePrefix { orphaned: true, .. }
        | ItemKind::Cache { .. }
        | ItemKind::Leftover => None,
    };
    check_safe_path(&item.path, home, expected_parent)?;
    if !item.path.exists() {
        return Ok(CleanResult::default());
    }
    if item.goes_to_trash {
        move_to_trash(&item.path, home, trash_override)?;
        Ok(CleanResult {
            trashed_bytes: item.size,
            removed_count: 1,
            ..Default::default()
        })
    } else {
        delete_path(&item.path)?;
        Ok(CleanResult {
            deleted_bytes: item.size,
            removed_count: 1,
            ..Default::default()
        })
    }
}

pub fn clean_leftovers(
    inventory: &StorageInventory,
    home: Option<&Path>,
    trash_override: Option<&Path>,
) -> CleanResult {
    let mut total = CleanResult::default();
    for item in inventory.items.iter().filter(|i| i.removable) {
        match remove_item(item, home, trash_override) {
            Ok(res) => {
                total.deleted_bytes = total.deleted_bytes.saturating_add(res.deleted_bytes);
                total.trashed_bytes = total.trashed_bytes.saturating_add(res.trashed_bytes);
                total.removed_count += res.removed_count;
            }
            Err(err) => total.errors.push(err),
        }
    }
    total
}

fn delete_path(path: &Path) -> Result<(), String> {
    let res = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => Err(e),
    };
    res.map_err(|e| format!("Could not delete {}: {e}", path.display()))
}

fn move_to_trash(
    path: &Path,
    home: Option<&Path>,
    trash_override: Option<&Path>,
) -> Result<(), String> {
    let trash_root = trash_override
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .map(|d| d.join("Trash"))
        })
        .or_else(|| home.map(|h| h.join(".local/share/Trash")))
        .ok_or("Could not locate system Trash directory.")?;
    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    fs::create_dir_all(&files_dir).map_err(|e| format!("Could not create Trash: {e}"))?;
    fs::create_dir_all(&info_dir).map_err(|e| format!("Could not create Trash info: {e}"))?;

    let base_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".into());
    let mut name = base_name.clone();
    let mut idx = 2u32;
    while files_dir.join(&name).exists() || info_dir.join(format!("{name}.trashinfo")).exists() {
        name = format!("{base_name}.{idx}");
        idx += 1;
    }
    let dest = files_dir.join(&name);
    let info_file = info_dir.join(format!("{name}.trashinfo"));
    let info_content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&path.to_string_lossy()),
        Local::now().format("%Y-%m-%dT%H:%M:%S")
    );
    fs::write(&info_file, info_content)
        .map_err(|e| format!("Could not write trash metadata: {e}"))?;

    if fs::rename(path, &dest).is_err() {
        // Cross-filesystem move to trash: copy then remove original.
        if let Err(err) = copy_recursive(path, &dest) {
            let _ = fs::remove_file(&info_file);
            let _ = fs::remove_dir_all(&dest);
            return Err(format!("Could not move {} to Trash: {err}", path.display()));
        }
        if let Err(err) = delete_path(path) {
            let _ = fs::remove_file(&info_file);
            return Err(err);
        }
    }
    Ok(())
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn copy_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else if meta.is_file() {
        fs::copy(src, dst)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_checks_refuse_shallow_relative_traversal_home_and_wrong_parent() {
        let home = Path::new("/home/alice");
        assert!(check_safe_path(Path::new("a/b/c"), Some(home), None).is_err());
        assert!(check_safe_path(Path::new("/home"), Some(home), None).is_err());
        assert!(check_safe_path(Path::new("/home/alice"), Some(home), None).is_err());
        assert!(check_safe_path(Path::new("/a/b"), Some(home), None).is_err());
        assert!(check_safe_path(Path::new("/a/b/../c/d"), Some(home), None).is_err());
        assert!(
            check_safe_path(
                Path::new("/mnt/games/steamapps/compatdata/12345"),
                Some(home),
                Some("compatdata")
            )
            .is_ok()
        );
        assert!(
            check_safe_path(
                Path::new("/mnt/games/steamapps/common/12345"),
                Some(home),
                Some("compatdata")
            )
            .is_err()
        );
    }

    #[test]
    fn cleans_caches_and_trashes_compatdata_while_refusing_games() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home/user");
        let trash = dir.path().join("trash");
        let cache = dir.path().join("var/cache/artwork");
        let compat = dir.path().join("steam/steamapps/compatdata/999");
        let game_dir = dir.path().join("steam/steamapps/common/Portal");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("a.png"), [0u8; 64]).unwrap();
        fs::create_dir_all(&compat).unwrap();
        fs::write(compat.join("user.reg"), [1u8; 128]).unwrap();
        fs::create_dir_all(&game_dir).unwrap();

        let game_item = StorageItem {
            title: "Portal".into(),
            subtitle: "Steam".into(),
            kind: ItemKind::Game {
                key: "steam:42".into(),
                store: "steam".into(),
            },
            path: game_dir.clone(),
            disk: None,
            size: 1000,
            removable: false,
            goes_to_trash: false,
        };
        assert!(remove_item(&game_item, Some(&home), Some(&trash)).is_err());

        let cache_item = StorageItem {
            title: "Artwork cache".into(),
            subtitle: "Rebuildable cache".into(),
            kind: ItemKind::Cache {
                name: "artwork".into(),
            },
            path: cache.clone(),
            disk: None,
            size: 64,
            removable: true,
            goes_to_trash: false,
        };
        let compat_item = StorageItem {
            title: "Steam prefix 999".into(),
            subtitle: "Orphaned compatdata".into(),
            kind: ItemKind::SteamCompatData {
                appid: 999,
                orphaned: true,
            },
            path: compat.clone(),
            disk: None,
            size: 128,
            removable: true,
            goes_to_trash: true,
        };
        let inv = StorageInventory {
            disks: vec![],
            items: vec![game_item, cache_item, compat_item],
            total_reclaimable: 192,
            leftover_count: 2,
        };
        let res = clean_leftovers(&inv, Some(&home), Some(&trash));
        assert!(res.errors.is_empty());
        assert_eq!(res.deleted_bytes, 64);
        assert_eq!(res.trashed_bytes, 128);
        assert_eq!(res.removed_count, 2);
        assert!(!cache.exists());
        assert!(!compat.exists());
        assert!(trash.join("files/999/user.reg").is_file());
        assert!(trash.join("info/999.trashinfo").is_file());
        assert!(game_dir.exists());
    }
}
