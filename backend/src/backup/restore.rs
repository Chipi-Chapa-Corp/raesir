use super::{FORMAT, Lock, Manifest, Part, Reason, snapshot};
use crate::platform;
use chrono::Local;
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const SYNC_IDENTITY_FIELDS: [&str; 2] = ["deviceId", "deviceName"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub snapshot: PathBuf,
    pub created_at: String,
    pub parts: Vec<Part>,
    pub written: usize,
    pub removed: usize,
    pub rewritten: usize,
    pub safety_backup: Option<PathBuf>,
}

struct SourceFile {
    rel: String,
    path: PathBuf,
    sha256: String,
    size: u64,
}

fn collect_sources(snapshot_dir: &Path, parts: &[Part]) -> Result<(Vec<SourceFile>, Manifest), String> {
    let manifest = Manifest::read(snapshot_dir)?;
    if manifest.format > FORMAT {
        return Err("This backup was created by a newer version of Raesir.".into());
    }
    let files = manifest
        .files
        .iter()
        .filter(|entry| parts.contains(&entry.part))
        .map(|entry| SourceFile {
            rel: entry.path.clone(),
            path: snapshot_dir.join("data").join(&entry.path),
            sha256: entry.sha256.clone(),
            size: entry.size,
        })
        .collect();
    Ok((files, manifest))
}

pub fn verify_snapshot(snapshot_dir: &Path, parts: &[Part]) -> Result<Manifest, String> {
    let (files, manifest) = collect_sources(snapshot_dir, parts)?;
    verify_files(&files)?;
    Ok(manifest)
}

fn verify_files(files: &[SourceFile]) -> Result<(), String> {
    for file in files {
        let size_ok = fs::metadata(&file.path).is_ok_and(|m| m.len() == file.size);
        let hash_ok = snapshot::hash_file(&file.path).is_ok_and(|got| got == file.sha256);
        if !size_ok || !hash_ok {
            return Err(format!(
                "Backup verification failed: {} is missing or corrupted.",
                file.rel
            ));
        }
    }
    Ok(())
}

pub fn restore(
    data_dir: &Path,
    snapshot_dir: &Path,
    parts: &[Part],
    safety_folder: Option<&Path>,
) -> Result<Restored, String> {
    let Some(_lock) = Lock::acquire() else {
        return Err("Another backup or restore operation is already running.".into());
    };
    let info = snapshot::read_info(snapshot_dir)
        .ok_or_else(|| format!("{} is not a valid Raesir backup.", snapshot_dir.display()))?;
    let active_parts: Vec<Part> = parts
        .iter()
        .copied()
        .filter(|p| info.parts.contains(p))
        .collect();
    let (files, manifest) = collect_sources(snapshot_dir, &active_parts)?;
    verify_files(&files)?;

    let safety_backup = if let Some(folder) = safety_folder.filter(|f| f.is_dir()) {
        if data_dir.is_dir() && snapshot::check_destination(folder, data_dir).is_ok() {
            Some(
                snapshot::create(data_dir, folder, &Part::ALL, Reason::BeforeRestore, Local::now())?
                    .path,
            )
        } else {
            None
        }
    } else {
        None
    };

    let rewrites = build_rewrites(&manifest, data_dir);
    let sync_path = data_dir.join("sync.json");
    let own_identity = read_sync_identity(&sync_path);

    let mut restored = Restored {
        snapshot: snapshot_dir.to_path_buf(),
        created_at: info.created_at,
        parts: active_parts.clone(),
        safety_backup,
        ..Default::default()
    };

    let mut kept = HashSet::new();
    for file in &files {
        let dest = data_dir.join(&file.rel);
        let raw = fs::read(&file.path)
            .map_err(|e| format!("Could not read {}: {e}", file.path.display()))?;
        let bytes = match rewrite_paths(&file.rel, &raw, &rewrites) {
            Some(changed) => {
                restored.rewritten += 1;
                changed
            }
            None => raw,
        };
        let bytes = if file.rel == "sync.json" {
            preserve_sync_identity(&bytes, &own_identity)
        } else {
            bytes
        };
        write_atomic(&dest, &bytes)?;
        restored.written += 1;
        kept.insert(file.rel.clone());
    }

    if active_parts.contains(&Part::Settings)
        && !own_identity.is_empty()
        && kept.insert("sync.json".into())
    {
        write_atomic(&sync_path, &preserve_sync_identity(b"{}", &own_identity))?;
    }

    for existing in snapshot::walk_classified(data_dir) {
        if active_parts.contains(&existing.part)
            && !kept.contains(&existing.rel)
            && fs::remove_file(&existing.path).is_ok()
        {
            restored.removed += 1;
        }
    }

    Ok(restored)
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", dest.display()))?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| format!("Could not write {}: {e}", dest.display()))?;
    temp.persist(dest)
        .map_err(|e| format!("Could not replace {}: {e}", dest.display()))?;
    Ok(())
}

fn read_sync_identity(sync_path: &Path) -> serde_json::Map<String, serde_json::Value> {
    let parsed = fs::read(sync_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let Some(serde_json::Value::Object(mut obj)) = parsed else {
        return Default::default();
    };
    obj.retain(|k, _| SYNC_IDENTITY_FIELDS.contains(&k.as_str()));
    obj
}

fn preserve_sync_identity(
    bytes: &[u8],
    own: &serde_json::Map<String, serde_json::Value>,
) -> Vec<u8> {
    let mut obj = match serde_json::from_slice::<serde_json::Value>(bytes) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    for key in SYNC_IDENTITY_FIELDS {
        match own.get(key) {
            Some(val) => {
                obj.insert(key.to_owned(), val.clone());
            }
            None => {
                obj.remove(key);
            }
        }
    }
    serde_json::to_vec_pretty(&obj).unwrap_or_default()
}

pub(crate) fn build_rewrites(manifest: &Manifest, data_dir: &Path) -> Vec<(String, String)> {
    let home = platform::home()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pairs = [
        (
            manifest.data_root.clone(),
            data_dir.to_string_lossy().into_owned(),
        ),
        (manifest.home.clone(), home),
    ];
    let mut out = Vec::new();
    for (old, new) in pairs
        .into_iter()
        .filter(|(old, new)| !old.is_empty() && !new.is_empty() && old != new)
    {
        let normalized_new = new.replace('\\', "/");
        if old.contains('\\') {
            out.push((old.replace('\\', "\\\\"), normalized_new.clone()));
        }
        out.push((old, normalized_new));
    }
    out
}

pub fn replace_path_prefix(text: &str, old: &str, new: &str) -> Option<String> {
    if old.is_empty() || old == new || !text.contains(old) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut changed = false;
    while let Some(idx) = rest.find(old) {
        let before_ok = idx == 0
            || matches!(
                rest[..idx].chars().next_back(),
                Some('"' | '\'' | '=' | ' ' | '\t' | '\n' | '\r' | ':' | ',' | '[')
            );
        let after = &rest[idx + old.len()..];
        let after_ok = after.is_empty()
            || matches!(
                after.chars().next(),
                Some('/' | '\\' | '"' | '\'' | ' ' | '\t' | '\n' | '\r' | ',' | '}' | ']')
            );
        out.push_str(&rest[..idx]);
        if before_ok && after_ok {
            out.push_str(new);
            changed = true;
        } else {
            out.push_str(old);
        }
        rest = after;
    }
    out.push_str(rest);
    changed.then_some(out)
}

fn rewrite_paths(rel: &str, bytes: &[u8], rewrites: &[(String, String)]) -> Option<Vec<u8>> {
    if rewrites.is_empty()
        || ![".json", ".ini", ".cfg", ".conf", ".txt"]
            .iter()
            .any(|ext| rel.ends_with(ext))
    {
        return None;
    }
    let mut text = std::str::from_utf8(bytes).ok()?.to_owned();
    let mut changed = false;
    for (old, new) in rewrites {
        if let Some(next) = replace_path_prefix(&text, old, new) {
            text = next;
            changed = true;
        }
    }
    changed.then(|| text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::snapshot::tests::fixture_data;

    #[test]
    fn restores_with_sha256_verification_safety_snapshot_and_path_rewriting() {
        let _guard = crate::backup::test_lock();
        let dir = tempfile::tempdir().unwrap();
        let data = fixture_data(dir.path());
        let backups = dir.path().join("backups");
        fs::create_dir(&backups).unwrap();
        let data_str = data.to_string_lossy().replace('\\', "/");
        fs::write(
            data.join("saves.json"),
            format!(r#"{{"enabled":true,"backupPath":"{data_str}/save-backups"}}"#),
        )
        .unwrap();
        let created =
            snapshot::create(&data, &backups, &Part::ALL, Reason::Manual, Local::now()).unwrap();

        fs::write(data.join("ui.json"), r#"{"zoom":99}"#).unwrap();
        fs::write(data.join("overrides/extra.json"), "{}").ok();
        fs::create_dir_all(data.join("overrides")).unwrap();
        fs::write(data.join("overrides/extra.json"), "{}").unwrap();
        fs::write(data.join("tools/bin/ludusavi"), "untouched").unwrap();

        let done = restore(&data, &created.path, &Part::ALL, Some(&backups)).unwrap();
        assert!(done.safety_backup.is_some());
        assert_eq!(fs::read_to_string(data.join("ui.json")).unwrap(), r#"{"zoom":16}"#);
        assert!(!data.join("overrides/extra.json").exists());
        assert_eq!(
            fs::read_to_string(data.join("tools/bin/ludusavi")).unwrap(),
            "untouched"
        );

        let moved = dir.path().join("other-machine-data");
        let done_moved = restore(&moved, &created.path, &Part::ALL, None).unwrap();
        assert!(done_moved.rewritten >= 1);
        let moved_str = moved.to_string_lossy().replace('\\', "/");
        let parsed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(moved.join("saves.json")).unwrap()).unwrap();
        assert_eq!(parsed["backupPath"], format!("{moved_str}/save-backups"));
    }

    #[test]
    fn corrupted_backup_fails_verification_without_modifying_live_data() {
        let _guard = crate::backup::test_lock();
        let dir = tempfile::tempdir().unwrap();
        let data = fixture_data(dir.path());
        let backups = dir.path().join("backups");
        fs::create_dir(&backups).unwrap();
        let created =
            snapshot::create(&data, &backups, &Part::ALL, Reason::Manual, Local::now()).unwrap();

        fs::write(created.path.join("data/ui.json"), r#"{"tampered":true}"#).unwrap();
        fs::write(data.join("ui.json"), r#"{"live":true}"#).unwrap();

        let err = restore(&data, &created.path, &Part::ALL, None).unwrap_err();
        assert!(err.contains("ui.json"));
        assert_eq!(
            fs::read_to_string(data.join("ui.json")).unwrap(),
            r#"{"live":true}"#
        );
    }

    #[test]
    fn cross_os_windows_escaped_paths_and_sync_identity_are_handled() {
        let _guard = crate::backup::test_lock();
        let dir = tempfile::tempdir().unwrap();
        let data = fixture_data(dir.path());
        let backups = dir.path().join("backups");
        fs::create_dir(&backups).unwrap();
        fs::write(
            data.join("sync.json"),
            r#"{"deviceId":"other-pc","deviceName":"Desk","syncLibrary":true}"#,
        )
        .unwrap();
        let created =
            snapshot::create(&data, &backups, &Part::ALL, Reason::Manual, Local::now()).unwrap();

        fs::write(
            data.join("sync.json"),
            r#"{"deviceId":"this-pc","deviceName":"Deck","syncLibrary":false}"#,
        )
        .unwrap();
        restore(&data, &created.path, &[Part::Settings], None).unwrap();
        let synced: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(data.join("sync.json")).unwrap()).unwrap();
        assert_eq!(synced["deviceId"], "this-pc");
        assert_eq!(synced["deviceName"], "Deck");
        assert_eq!(synced["syncLibrary"], true);

        let win_manifest = Manifest {
            format: FORMAT,
            app_version: "0.2.0".into(),
            created_at: String::new(),
            reason: Reason::Manual,
            host: "WIN".into(),
            home: r"C:\Users\alice".into(),
            data_root: r"C:\Users\alice\AppData\Roaming\raesir".into(),
            parts: vec![],
            summary: Default::default(),
            files: vec![],
        };
        let rewrites = build_rewrites(&win_manifest, Path::new("/home/bob/.local/share/raesir"));
        let json = r#"{"root":"C:\\Users\\alice\\AppData\\Roaming\\raesir\\saves","other":"/home/alice2/x"}"#;
        let out = String::from_utf8(rewrite_paths("saves.json", json.as_bytes(), &rewrites).unwrap())
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["root"], r"/home/bob/.local/share/raesir\saves");
        assert_eq!(v["other"], "/home/alice2/x");
    }
}
