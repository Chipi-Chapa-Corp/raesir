use super::{
    FORMAT, FileEntry, MANIFEST_FILE, Manifest, Part, Reason, Summary, classify_rel, hostname,
    summarize_data,
};
use crate::platform;
use chrono::{DateTime, Local, SecondsFormat, Utc};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const PREFIX: &str = "raesir-";
const PARTIAL: &str = ".partial";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub path: PathBuf,
    pub created_at: String,
    pub reason: Reason,
    pub app_version: String,
    pub parts: Vec<Part>,
    pub summary: Summary,
}

impl Info {
    pub fn created(&self) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(&self.created_at)
            .ok()
            .map(|d| d.with_timezone(&Utc))
    }
}

#[derive(Clone, Debug)]
pub struct Created {
    pub path: PathBuf,
    pub summary: Summary,
}

#[derive(Clone, Debug)]
pub(crate) struct FoundFile {
    pub rel: String,
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ms: i64,
    pub part: Part,
}

pub fn check_destination(folder: &Path, data_dir: &Path) -> Result<(), String> {
    let folder = normalize(folder);
    let data = normalize(data_dir);
    if folder == data || folder.starts_with(&data) {
        return Err("Backup folder cannot be inside Raesir's data directory.".into());
    }
    Ok(())
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

pub(crate) fn walk_classified(data_dir: &Path) -> Vec<FoundFile> {
    let mut out = Vec::new();
    let mut stack = vec![data_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let Ok(rel_path) = path.strip_prefix(data_dir) else {
                continue;
            };
            let rel = rel_path.to_string_lossy().replace('\\', "/");
            let Some(part) = classify_rel(&rel) else {
                continue;
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            out.push(FoundFile {
                rel,
                path,
                size: meta.len(),
                mtime_ms,
                part,
            });
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

pub fn create(
    data_dir: &Path,
    folder: &Path,
    parts: &[Part],
    reason: Reason,
    now: DateTime<Local>,
) -> Result<Created, String> {
    if !data_dir.is_dir() {
        return Err(format!("Data directory {} does not exist.", data_dir.display()));
    }
    check_destination(folder, data_dir)?;
    sweep_partials(folder);
    let name = free_name(folder, now);
    let partial = folder.join(format!("{name}{PARTIAL}"));
    let prev = previous(folder);
    let summary = match fill(data_dir, &partial, parts, reason, now, prev) {
        Ok(s) => s,
        Err(e) => {
            let _ = fs::remove_dir_all(&partial);
            return Err(e);
        }
    };
    let final_path = folder.join(&name);
    fs::rename(&partial, &final_path)
        .map_err(|e| format!("Could not finalize backup {}: {e}", final_path.display()))?;
    Ok(Created {
        path: final_path,
        summary,
    })
}

fn previous(folder: &Path) -> Option<(PathBuf, HashMap<String, FileEntry>)> {
    let newest = list(folder).into_iter().next()?;
    let manifest = Manifest::read(&newest.path).ok()?;
    let map = manifest
        .files
        .into_iter()
        .map(|entry| (entry.path.clone(), entry))
        .collect();
    Some((newest.path, map))
}

fn fill(
    data_dir: &Path,
    partial: &Path,
    parts: &[Part],
    reason: Reason,
    now: DateTime<Local>,
    prev: Option<(PathBuf, HashMap<String, FileEntry>)>,
) -> Result<Summary, String> {
    fs::create_dir(partial)
        .map_err(|e| format!("Could not create {}: {e}", partial.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(partial, fs::Permissions::from_mode(0o700));
    }
    let mut files = Vec::new();
    let mut bytes = 0u64;
    let mut new_bytes = 0u64;
    for found in walk_classified(data_dir) {
        if !parts.contains(&found.part) {
            continue;
        }
        let dest = partial.join("data").join(&found.rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let linked = prev.as_ref().and_then(|(prev_dir, map)| {
            let old = map.get(&found.rel)?;
            if old.size != found.size || old.mtime_ms != found.mtime_ms {
                return None;
            }
            let prev_file = prev_dir.join("data").join(&found.rel);
            if fs::metadata(&prev_file).ok()?.len() != old.size {
                return None;
            }
            fs::hard_link(&prev_file, &dest).ok()?;
            Some(old.sha256.clone())
        });
        let (sha256, size) = match linked {
            Some(sha) => (sha, found.size),
            None => match copy_hashed(&found.path, &dest) {
                Ok((sha, size)) => {
                    new_bytes += size;
                    (sha, size)
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(format!("Could not copy {}: {e}", found.path.display()));
                }
            },
        };
        bytes += size;
        files.push(FileEntry {
            path: found.rel,
            size,
            mtime_ms: found.mtime_ms,
            sha256,
            part: found.part,
        });
    }
    let mut summary = summarize_data(&partial.join("data"));
    summary.files = files.len();
    summary.bytes = bytes;
    summary.new_bytes = new_bytes;
    let home = platform::home()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    let manifest = Manifest {
        format: FORMAT,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_at: now
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true),
        reason,
        host: hostname(),
        home,
        data_root: data_dir.to_string_lossy().into_owned(),
        parts: parts.to_vec(),
        summary: summary.clone(),
        files,
    };
    manifest.write(partial)?;
    Ok(summary)
}

pub(crate) fn copy_hashed(src: &Path, dst: &Path) -> io::Result<(String, u64)> {
    let mut input = fs::File::open(src)?;
    let mut output = fs::File::create(dst)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        output.write_all(&buf[..n])?;
        total += n as u64;
    }
    output.sync_all()?;
    Ok((hex(&hasher.finalize()), total))
}

pub(crate) fn hash_file(path: &Path) -> io::Result<String> {
    let mut input = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn free_name(folder: &Path, now: DateTime<Local>) -> String {
    let base = format!("{PREFIX}{}", now.format("%Y-%m-%d_%H%M%S"));
    let mut name = base.clone();
    let mut n = 2;
    while folder.join(&name).exists() || folder.join(format!("{name}{PARTIAL}")).exists() {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
}

fn sweep_partials(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(PREFIX) && name.ends_with(PARTIAL) && entry.path().is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

pub fn list(folder: &Path) -> Vec<Info> {
    let mut out: Vec<Info> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.starts_with(PREFIX) && !name.ends_with(PARTIAL)).then(|| read_info(&e.path()))?
        })
        .collect();
    out.sort_by_key(|info| std::cmp::Reverse(info.created()));
    out
}

pub fn read_info(path: &Path) -> Option<Info> {
    if !path.join(MANIFEST_FILE).is_file() {
        return None;
    }
    let manifest = Manifest::read(path).ok()?;
    Some(Info {
        path: path.to_path_buf(),
        created_at: manifest.created_at,
        reason: manifest.reason,
        app_version: manifest.app_version,
        parts: manifest.parts,
        summary: manifest.summary,
    })
}

pub fn prune(folder: &Path, keep: u32) -> Vec<PathBuf> {
    if keep == 0 {
        return Vec::new();
    }
    let mut removed = Vec::new();
    for info in list(folder).into_iter().skip(keep as usize) {
        if fs::remove_dir_all(&info.path).is_ok() {
            removed.push(info.path);
        }
    }
    removed
}

pub fn delete(path: &Path) -> Result<(), String> {
    if read_info(path).is_none() {
        return Err(format!("{} is not a Raesir backup.", path.display()));
    }
    fs::remove_dir_all(path).map_err(|e| format!("Could not remove {}: {e}", path.display()))
}

pub fn folder_usage(folder: &Path) -> u64 {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut total = 0u64;
    let mut stack: Vec<PathBuf> = list(folder).into_iter().map(|i| i.path).collect();
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                #[cfg(unix)]
                let unique = seen.insert((meta.dev(), meta.ino()));
                #[cfg(not(unix))]
                let unique = true;
                if unique {
                    total += meta.len();
                }
            }
        }
    }
    total
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::TimeZone;

    pub(crate) fn fixture_data(root: &Path) -> PathBuf {
        let data = root.join("data");
        for (rel, content) in [
            ("ui.json", r#"{"zoom":16}"#),
            ("saves.json", r#"{"enabled":true}"#),
            ("personal-state.json", r#"{"games":{"steam:42":{"favourite":true}}}"#),
            ("sessions.json", r#"{"games":{"steam:42":{"sessions":[{"startedAt":"2026-12-01T10:00:00Z","durationSeconds":300}]}}}"#),
            ("inventory.json", r#"{"catalog":[{"key":"steam:42"},{"key":"epic:abc"}]}"#),
            ("mods/profiles.json", r#"{"profiles":[]}"#),
            ("tools/bin/ludusavi", "binary"),
            ("save-backups/Portal/save.zip", "zip"),
            ("logs/app.log", "log"),
        ] {
            let file = data.join(rel);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }
        data
    }

    fn at(h: u32, m: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 8, h, m, 0).unwrap()
    }

    #[test]
    fn incremental_hard_links_pruning_and_destination_safety() {
        let dir = tempfile::tempdir().unwrap();
        let data = fixture_data(dir.path());
        let backups = dir.path().join("backups");
        fs::create_dir(&backups).unwrap();

        assert!(create(&data, &data.join("sub"), &Part::ALL, Reason::Manual, at(10, 0)).is_err());

        fs::create_dir_all(backups.join("raesir-2026-01-01_000000.partial/data")).unwrap();
        let first = create(&data, &backups, &Part::ALL, Reason::Manual, at(10, 0)).unwrap();
        assert!(!backups.join("raesir-2026-01-01_000000.partial").exists());
        assert!(first.path.join("data/ui.json").is_file());
        assert!(first.path.join("data/personal-state.json").is_file());
        assert!(first.path.join("data/mods/profiles.json").is_file());
        assert!(!first.path.join("data/tools").exists());
        assert!(!first.path.join("data/save-backups").exists());
        assert!(!first.path.join("data/logs").exists());
        assert_eq!(first.summary.games, 2);
        assert_eq!(first.summary.sessions, 1);
        assert_eq!(first.summary.new_bytes, first.summary.bytes);

        let edited = data.join("ui.json");
        let backed_up = fs::metadata(&edited).unwrap().modified().unwrap();
        fs::write(&edited, r#"{"zoom":18}"#).unwrap();
        fs::File::options()
            .write(true)
            .open(&edited)
            .unwrap()
            .set_modified(backed_up + std::time::Duration::from_secs(1))
            .unwrap();
        let second = create(&data, &backups, &Part::ALL, Reason::Scheduled, at(11, 0)).unwrap();
        assert_eq!(second.summary.new_bytes, r#"{"zoom":18}"#.len() as u64);

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let ino = |p: &Path| fs::metadata(p).unwrap().ino();
            assert_eq!(
                ino(&first.path.join("data/personal-state.json")),
                ino(&second.path.join("data/personal-state.json"))
            );
            assert_ne!(
                ino(&first.path.join("data/ui.json")),
                ino(&second.path.join("data/ui.json"))
            );
        }

        let third = create(&data, &backups, &Part::ALL, Reason::Scheduled, at(12, 0)).unwrap();
        assert_eq!(list(&backups).len(), 3);
        let removed = prune(&backups, 2);
        assert_eq!(removed, vec![first.path.clone()]);
        assert_eq!(list(&backups).len(), 2);
        assert!(third.path.join("data/personal-state.json").is_file());

        let unrelated = backups.join("unrelated-dir");
        fs::create_dir(&unrelated).unwrap();
        assert!(delete(&unrelated).is_err());
    }
}
