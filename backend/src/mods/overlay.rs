//! Virtual mod mounting via `fuse-overlayfs` on Linux, stale mount recovery,
//! and runtime `overwrite/` layer management.
use super::launch;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(target_os = "linux")]
use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
const MOUNT_WAIT: Duration = Duration::from_secs(5);
#[cfg(target_os = "linux")]
const BUSY_RETRY: Duration = Duration::from_millis(250);
#[cfg(target_os = "linux")]
const BUSY_FOR: Duration = Duration::from_secs(5);
#[cfg(target_os = "linux")]
const FSTYPE_PREFIX: &str = "fuse.fuse-overlayfs";

static MOUNT_RECORDS_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlaySupport {
    pub overlay_bin: Option<PathBuf>,
    pub fusermount: Option<PathBuf>,
    pub dev_fuse: bool,
    pub flatpak: bool,
}

impl OverlaySupport {
    pub fn ready(&self) -> bool {
        !self.flatpak
            && self.overlay_bin.is_some()
            && self.fusermount.is_some()
            && self.dev_fuse
    }
}

pub fn is_flatpak() -> bool {
    is_flatpak_with(
        Path::new("/.flatpak-info").exists(),
        std::env::var_os("FLATPAK_ID").as_deref(),
    )
}

fn is_flatpak_with(flatpak_info_exists: bool, flatpak_id: Option<&OsStr>) -> bool {
    flatpak_info_exists || flatpak_id.is_some_and(|id| !id.is_empty())
}

pub fn support(data_dir: &Path) -> OverlaySupport {
    #[cfg(target_os = "linux")]
    {
        let flatpak = is_flatpak();
        if flatpak {
            return OverlaySupport {
                overlay_bin: None,
                fusermount: None,
                dev_fuse: false,
                flatpak: true,
            };
        }
        let tools_bin = data_dir.join("tools/bin");
        OverlaySupport {
            overlay_bin: find_overlay_bin(&tools_bin),
            fusermount: find_fusermount(),
            dev_fuse: Path::new("/dev/fuse").exists(),
            flatpak: false,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = data_dir;
        OverlaySupport {
            overlay_bin: None,
            fusermount: None,
            dev_fuse: false,
            flatpak: false,
        }
    }
}

pub fn available(data_dir: &Path) -> bool {
    support(data_dir).ready()
}

#[cfg(target_os = "linux")]
fn find_overlay_bin(tools_bin: &Path) -> Option<PathBuf> {
    find_overlay_in(
        std::env::var_os("RAESIR_FUSE_OVERLAYFS").as_deref(),
        std::env::var_os("PATH").as_deref(),
        tools_bin,
    )
}

#[cfg(target_os = "linux")]
fn find_overlay_in(
    env: Option<&OsStr>,
    path: Option<&OsStr>,
    tools_bin: &Path,
) -> Option<PathBuf> {
    if let Some(p) = env
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .filter(|p| is_executable(p))
    {
        return Some(p);
    }
    on_path("fuse-overlayfs", path)
        .or_else(|| Some(tools_bin.join("fuse-overlayfs")).filter(|p| is_executable(p)))
}

#[cfg(target_os = "linux")]
fn find_fusermount() -> Option<PathBuf> {
    let path = std::env::var_os("PATH");
    ["fusermount3", "fusermount"]
        .iter()
        .find_map(|name| on_path(name, path.as_deref()))
}

#[cfg(target_os = "linux")]
fn on_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

#[cfg(target_os = "linux")]
fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[derive(Clone, Debug)]
pub struct OverlayDirs {
    pub root: PathBuf,
}

impl OverlayDirs {
    pub fn for_game(mods_root: &Path, game_dir: &Path) -> Self {
        let canonical = game_dir
            .canonicalize()
            .unwrap_or_else(|_| game_dir.to_path_buf());
        let key = launch::hash(canonical.to_string_lossy().as_bytes());
        Self {
            root: mods_root.join("overlay").join(key),
        }
    }

    pub fn overwrite(&self) -> PathBuf {
        self.root.join("overwrite")
    }

    pub fn work(&self) -> PathBuf {
        self.root.join(".work")
    }

    pub fn links(&self) -> PathBuf {
        self.root.join(".layers")
    }

    pub fn layers_root(&self) -> PathBuf {
        self.root.join("layers")
    }

    pub fn mod_layer(&self, id: &str) -> PathBuf {
        self.layers_root().join(safe_layer_name(id))
    }
}

pub fn safe_layer_name(id: &str) -> String {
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

#[derive(Debug)]
pub struct OverlayMount {
    #[cfg(target_os = "linux")]
    game_dir: PathBuf,
    #[cfg(target_os = "linux")]
    mods_root: PathBuf,
    #[cfg(target_os = "linux")]
    fusermount: PathBuf,
    #[cfg(target_os = "linux")]
    done: bool,
}

impl OverlayMount {
    #[cfg(target_os = "linux")]
    pub fn game_dir(&self) -> &Path {
        &self.game_dir
    }

    #[cfg(target_os = "linux")]
    pub fn unmount(mut self) -> bool {
        self.release()
    }

    #[cfg(target_os = "linux")]
    fn release(&mut self) -> bool {
        if self.done {
            return true;
        }
        self.done = true;
        let gone = unmount_dir(&self.fusermount, &self.game_dir);
        if gone {
            record_remove(&self.mods_root, &self.game_dir);
        }
        gone
    }
}

#[cfg(target_os = "linux")]
impl Drop for OverlayMount {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(target_os = "linux")]
pub fn mount(
    data_dir: &Path,
    mods_root: &Path,
    dirs: &OverlayDirs,
    game_dir: &Path,
    layers: &[PathBuf],
) -> Result<OverlayMount, String> {
    let sup = support(data_dir);
    let overlay_bin = sup
        .overlay_bin
        .ok_or("fuse-overlayfs is not available on this system")?;
    let fusermount = sup
        .fusermount
        .ok_or("fusermount3 or fusermount is not available on this system")?;
    if !sup.dev_fuse {
        return Err("/dev/fuse is not available on this system".into());
    }
    mount_with_tools(&overlay_bin, &fusermount, mods_root, dirs, game_dir, layers)
}

#[cfg(target_os = "linux")]
pub fn mount_with_tools(
    overlay_bin: &Path,
    fusermount: &Path,
    mods_root: &Path,
    dirs: &OverlayDirs,
    game_dir: &Path,
    layers: &[PathBuf],
) -> Result<OverlayMount, String> {
    if is_overlay_at(game_dir) {
        if !unmount_dir(fusermount, game_dir) {
            return Err(format!(
                "{} is still mounted from an earlier run and could not be unmounted",
                game_dir.display()
            ));
        }
        record_remove(mods_root, game_dir);
    }
    let game = game_dir
        .canonicalize()
        .map_err(|_| format!("Cannot use {}: it is not a folder", game_dir.display()))?;
    if !game.is_dir() {
        return Err(format!("Cannot use {}: it is not a folder", game_dir.display()));
    }
    fs::create_dir_all(&dirs.root)
        .map_err(|e| format!("{}: {e}", dirs.root.display()))?;
    let canonical_root = dirs.root.canonicalize().map_err(|e| e.to_string())?;
    check_places(&game, &canonical_root)?;

    let link_dir = prepare_layers(dirs, &game, layers)?;
    let log_file = dirs.root.join(".mount.log");
    let stderr = fs::File::create(&log_file)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let options = build_mount_options(layers.len());
    let status = Command::new(overlay_bin)
        .current_dir(&link_dir)
        .arg("-o")
        .arg(&options)
        .arg(&game)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .status()
        .map_err(|e| format!("Could not start {}: {e}", overlay_bin.display()))?;
    let stderr_text = fs::read_to_string(&log_file).unwrap_or_default();
    let _ = fs::remove_file(&log_file);
    if !status.success() {
        return Err(format!(
            "fuse-overlayfs failed: {}",
            first_lines(&stderr_text, status.code())
        ));
    }
    if !wait_until(|| is_overlay_at(&game)) {
        let _ = unmount_dir(fusermount, &game);
        return Err(format!(
            "fuse-overlayfs did not mount {}: {}",
            game.display(),
            first_lines(&stderr_text, None)
        ));
    }
    record_add(mods_root, &game);
    Ok(OverlayMount {
        game_dir: game,
        mods_root: mods_root.to_path_buf(),
        fusermount: fusermount.to_path_buf(),
        done: false,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn mount(
    _data_dir: &Path,
    _mods_root: &Path,
    _dirs: &OverlayDirs,
    _game_dir: &Path,
    _layers: &[PathBuf],
) -> Result<OverlayMount, String> {
    Err("fuse-overlayfs is only supported on Linux".into())
}

/// Builds the `-o` argument for `fuse-overlayfs`. Input `layers` are ordered
/// lowest priority first, so `lowerdir` lists them in reverse (highest
/// priority first) with the vanilla `game` folder last.
#[cfg(target_os = "linux")]
pub(crate) fn build_mount_options(layer_count: usize) -> String {
    let lower: Vec<String> = (0..layer_count)
        .rev()
        .map(|i| format!("{i:03}"))
        .chain(std::iter::once("game".to_string()))
        .collect();
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    format!(
        "lowerdir={},upperdir=upper,workdir=work,squash_to_uid={uid},squash_to_gid={gid}",
        lower.join(":")
    )
}

#[cfg(target_os = "linux")]
fn prepare_layers(dirs: &OverlayDirs, game: &Path, layers: &[PathBuf]) -> Result<PathBuf, String> {
    let dir = dirs.links();
    let err = |e: io::Error| format!("{}: {e}", dir.display());
    remove_any(&dir).map_err(err)?;
    fs::create_dir_all(&dir).map_err(err)?;
    for folder in [dirs.overwrite(), dirs.work()] {
        fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let link = |target: &Path, name: &str| {
        std::os::unix::fs::symlink(target, dir.join(name)).map_err(err)
    };
    for (i, layer) in layers.iter().enumerate() {
        link(layer, &format!("{i:03}"))?;
    }
    link(game, "game")?;
    link(&dirs.overwrite(), "upper")?;
    link(&dirs.work(), "work")?;
    Ok(dir)
}

#[cfg(target_os = "linux")]
fn check_places(game: &Path, mods_dir: &Path) -> Result<(), String> {
    let home = std::env::var_os("HOME").and_then(|h| PathBuf::from(h).canonicalize().ok());
    if game == Path::new("/") || home.as_deref() == Some(game) {
        return Err(format!("Mods cannot be applied over {}", game.display()));
    }
    if mods_dir.starts_with(game) || game.starts_with(mods_dir) {
        return Err("The mods folder and the game folder cannot be inside each other".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn first_lines(text: &str, code: Option<i32>) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect();
    match (lines.is_empty(), code) {
        (false, _) => lines.join(" "),
        (true, Some(c)) => format!("exit code {c}"),
        (true, None) => "no output".into(),
    }
}

#[cfg(target_os = "linux")]
fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() > MOUNT_WAIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(target_os = "linux")]
fn unmount_dir(fusermount: &Path, dir: &Path) -> bool {
    let run = |flag: &str| {
        Command::new(fusermount)
            .arg(flag)
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    let start = Instant::now();
    loop {
        if run("-u") || !is_overlay_at(dir) {
            return true;
        }
        if start.elapsed() >= BUSY_FOR {
            break;
        }
        std::thread::sleep(BUSY_RETRY);
    }
    let _ = run("-uz");
    !is_overlay_at(dir)
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MountInfo {
    point: PathBuf,
    fstype: String,
}

#[cfg(target_os = "linux")]
fn parse_mountinfo(text: &str) -> Vec<MountInfo> {
    text.lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let point = before.split(' ').nth(4)?;
            let fstype = after.split(' ').next()?;
            Some(MountInfo {
                point: PathBuf::from(unescape_mountinfo(point)),
                fstype: fstype.to_string(),
            })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn unescape_mountinfo(s: &str) -> OsString {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let octal = (b[i] == b'\\'
            && i + 3 < b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)))
        .then(|| {
            u32::from(b[i + 1] - b'0') * 64
                + u32::from(b[i + 2] - b'0') * 8
                + u32::from(b[i + 3] - b'0')
        })
        .and_then(|v| u8::try_from(v).ok());
        match octal {
            Some(v) => {
                out.push(v);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    OsString::from_vec(out)
}

#[cfg(target_os = "linux")]
fn read_mounts() -> Vec<MountInfo> {
    fs::read_to_string("/proc/self/mountinfo")
        .map(|text| parse_mountinfo(&text))
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
pub fn is_overlay_at(dir: &Path) -> bool {
    let canonical = dir.canonicalize().ok();
    read_mounts().iter().any(|m| {
        m.fstype.starts_with(FSTYPE_PREFIX)
            && (m.point == dir || canonical.as_deref() == Some(m.point.as_path()))
    })
}

#[cfg(not(target_os = "linux"))]
pub fn is_overlay_at(_dir: &Path) -> bool {
    false
}

pub fn is_ours_mounted(mods_root: &Path, dir: &Path) -> bool {
    let canonical = dir.canonicalize().ok();
    let recorded = read_records(mods_root)
        .iter()
        .any(|r| r == dir || canonical.as_deref() == Some(r.as_path()));
    recorded && is_overlay_at(dir)
}

fn records_file(mods_root: &Path) -> PathBuf {
    mods_root.join(".mounted.json")
}

fn read_records(mods_root: &Path) -> Vec<PathBuf> {
    fs::read(records_file(mods_root))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_records(mods_root: &Path, records: &[PathBuf]) {
    let file = records_file(mods_root);
    if records.is_empty() {
        let _ = remove_any(&file);
    } else {
        let _ = crate::storage::write_json(&file, &records);
    }
}

fn record_add(mods_root: &Path, dir: &Path) {
    let _lock = MOUNT_RECORDS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut records = read_records(mods_root);
    if !records.iter().any(|r| r == dir) {
        records.push(dir.to_path_buf());
        write_records(mods_root, &records);
    }
}

fn record_remove(mods_root: &Path, dir: &Path) {
    let _lock = MOUNT_RECORDS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut records = read_records(mods_root);
    let before = records.len();
    records.retain(|r| r != dir);
    if records.len() != before {
        write_records(mods_root, &records);
    }
}

/// Unmounts any stale `fuse-overlayfs` overlays left behind by a previous crash
/// for game folders that are no longer running.
pub fn cleanup_stale(mods_root: &Path, is_running: impl Fn(&Path) -> bool) -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        let records = {
            let _lock = MOUNT_RECORDS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            read_records(mods_root)
        };
        if records.is_empty() {
            return Vec::new();
        }
        let Some(fusermount) = find_fusermount() else {
            return Vec::new();
        };
        let mut errors = Vec::new();
        for dir in records {
            if is_running(&dir) {
                continue;
            }
            if !is_overlay_at(&dir) || unmount_dir(&fusermount, &dir) {
                record_remove(mods_root, &dir);
            } else {
                errors.push(format!(
                    "Could not unmount stale mod overlay at {}",
                    dir.display()
                ));
            }
        }
        errors
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (mods_root, is_running);
        Vec::new()
    }
}

pub fn unmount_ours(mods_root: &Path, dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if !is_ours_mounted(mods_root, dir) {
            return Ok(());
        }
        let fusermount = find_fusermount()
            .ok_or("fusermount3 or fusermount is required to unmount mod overlay")?;
        if unmount_dir(&fusermount, dir) {
            if let Ok(canonical) = dir.canonicalize() {
                record_remove(mods_root, &canonical);
            }
            record_remove(mods_root, dir);
            Ok(())
        } else {
            Err(format!("Could not unmount mod overlay at {}", dir.display()))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (mods_root, dir);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverwriteSummary {
    pub files: u64,
    pub bytes: u64,
    pub deleted: u64,
}

impl OverwriteSummary {
    pub fn total_entries(&self) -> u64 {
        self.files + self.deleted
    }

    pub fn is_empty(&self) -> bool {
        self.files == 0 && self.deleted == 0
    }
}

fn is_whiteout(name: &str, meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        if meta.file_type().is_char_device() && meta.rdev() == 0 {
            return true;
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    name.rsplit('/').next().is_some_and(|n| n.starts_with(".wh."))
}

fn is_opaque_marker(name: &str) -> bool {
    name.rsplit('/')
        .next()
        .is_some_and(|n| n.starts_with(".wh..wh."))
}

pub fn walk_files(root: &Path, visit: &mut impl FnMut(&str, &fs::Metadata)) {
    fn walk(dir: &Path, prefix: &str, visit: &mut impl FnMut(&str, &fs::Metadata)) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if meta.is_dir() {
                walk(&path, &rel, visit);
            } else if !meta.file_type().is_symlink() {
                visit(&rel, &meta);
            }
        }
    }
    if root.is_dir() {
        walk(root, "", visit);
    }
}

pub fn overwrite_summary(overwrite_dir: &Path) -> OverwriteSummary {
    let mut out = OverwriteSummary::default();
    walk_files(overwrite_dir, &mut |rel, meta| {
        if is_opaque_marker(rel) {
            return;
        }
        if is_whiteout(rel, meta) {
            out.deleted += 1;
        } else {
            out.files += 1;
            out.bytes += meta.len();
        }
    });
    out
}

pub fn list_overwrite_files(overwrite_dir: &Path, limit: usize) -> Vec<String> {
    let mut files = Vec::new();
    walk_files(overwrite_dir, &mut |rel, meta| {
        if !is_opaque_marker(rel) && !is_whiteout(rel, meta) {
            files.push(rel.to_owned());
        }
    });
    files.sort();
    files.truncate(limit);
    files
}

pub fn clear_overwrite(overwrite_dir: &Path) -> io::Result<()> {
    if !overwrite_dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(overwrite_dir)?.flatten() {
        remove_any(&entry.path())?;
    }
    Ok(())
}

/// Moves regular files from `from` to `to`, leaving whiteouts and symlinks in place.
pub fn move_overwrite_files(from: &Path, to: &Path) -> io::Result<Vec<PathBuf>> {
    fn move_rec(from: &Path, to: &Path, rel: &Path, moved: &mut Vec<PathBuf>) -> io::Result<()> {
        let Ok(entries) = fs::read_dir(from) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let path = entry.path();
            let meta = path.symlink_metadata()?;
            let child_rel = rel.join(&name);
            if meta.is_dir() {
                let sub = to.join(&name);
                fs::create_dir_all(&sub)?;
                move_rec(&path, &sub, &child_rel, moved)?;
                let _ = fs::remove_dir(&path);
                let _ = fs::remove_dir(&sub);
            } else if meta.is_file() && !is_whiteout(&name.to_string_lossy(), &meta) {
                let target = to.join(&name);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&path, &target).or_else(|_| {
                    fs::copy(&path, &target)
                        .map(|_| ())
                        .and_then(|_| fs::remove_file(&path))
                })?;
                moved.push(child_rel);
            }
        }
        Ok(())
    }
    let mut moved = Vec::new();
    move_rec(from, to, Path::new(""), &mut moved)?;
    Ok(moved)
}

pub fn remove_any(path: &Path) -> io::Result<()> {
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(path: PathBuf, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn flatpak_detection_disables_overlay_support() {
        assert!(is_flatpak_with(true, None));
        assert!(is_flatpak_with(false, Some(OsStr::new("com.chipichapa.raesir"))));
        assert!(!is_flatpak_with(false, None));
        assert!(!is_flatpak_with(false, Some(OsStr::new(""))));
        let flatpak = OverlaySupport {
            overlay_bin: Some("/usr/bin/fuse-overlayfs".into()),
            fusermount: Some("/usr/bin/fusermount3".into()),
            dev_fuse: true,
            flatpak: true,
        };
        assert!(!flatpak.ready());
    }

    #[test]
    fn overwrite_counts_files_and_whiteouts_and_clears_safely() {
        let dir = tempfile::tempdir().unwrap();
        let ov = dir.path().join("overwrite");
        write_file(ov.join("Data/Config/game.ini"), "written");
        write_file(ov.join("save.txt"), "12345");
        write_file(ov.join("Data/.wh.removed.esp"), "");
        write_file(ov.join("Data/.wh..wh..opq"), "");
        assert_eq!(
            overwrite_summary(&ov),
            OverwriteSummary {
                files: 2,
                bytes: 12,
                deleted: 1
            }
        );
        assert_eq!(list_overwrite_files(&ov, 10), ["Data/Config/game.ini", "save.txt"]);
        assert_eq!(list_overwrite_files(&ov, 1), ["Data/Config/game.ini"]);

        let target = dir.path().join("promoted");
        let moved = move_overwrite_files(&ov, &target).unwrap();
        assert_eq!(moved.len(), 2);
        assert_eq!(
            fs::read_to_string(target.join("Data/Config/game.ini")).unwrap(),
            "written"
        );
        assert!(ov.join("Data/.wh.removed.esp").exists());
        assert_eq!(overwrite_summary(&ov).files, 0);
        assert_eq!(overwrite_summary(&ov).deleted, 1);

        clear_overwrite(&ov).unwrap();
        assert!(ov.is_dir());
        assert!(overwrite_summary(&ov).is_empty());
    }

    #[test]
    fn mount_records_are_added_deduplicated_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        record_add(dir.path(), Path::new("/games/a"));
        record_add(dir.path(), Path::new("/games/a"));
        record_add(dir.path(), Path::new("/games/b"));
        assert_eq!(
            read_records(dir.path()),
            [PathBuf::from("/games/a"), PathBuf::from("/games/b")]
        );
        record_remove(dir.path(), Path::new("/games/a"));
        record_remove(dir.path(), Path::new("/games/b"));
        assert!(!records_file(dir.path()).exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mountinfo_unescapes_spaces_and_backslashes() {
        let text = "\
41 27 0:38 / /sys/fs/fuse/connections rw,nosuid - fusectl fusectl rw
2159 59 0:209 / /tmp/My\\040Games/a\\134b rw,nosuid,nodev - fuse.fuse-overlayfs fuse-overlayfs rw
2160 59 0:210 / /mnt rw - ext4 /dev/sda1 rw
malformed";
        let parsed = parse_mountinfo(text);
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed[1],
            MountInfo {
                point: PathBuf::from("/tmp/My Games/a\\b"),
                fstype: "fuse.fuse-overlayfs".into(),
            }
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mount_options_order_highest_priority_first_and_game_last() {
        let opts = build_mount_options(3);
        assert!(
            opts.starts_with("lowerdir=002:001:000:game,upperdir=upper,workdir=work,squash_to_uid="),
            "{opts}"
        );
        assert!(build_mount_options(0).starts_with("lowerdir=game,"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dangerous_mount_targets_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods/g");
        fs::create_dir_all(&mods).unwrap();
        assert!(check_places(Path::new("/"), &mods).is_err());
        assert!(check_places(dir.path(), &mods).is_err());
        assert!(check_places(&mods.join("sub"), &mods).is_err());
        let game = tempfile::tempdir().unwrap();
        assert!(check_places(game.path(), &mods).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn prepare_layers_creates_short_symlinks_for_special_paths() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = OverlayDirs {
            root: dir.path().join("overlay/g"),
        };
        let game = dir.path().join("game dir");
        let layer_a = dir.path().join("layer a,b:c");
        let layer_b = dir.path().join("layer b");
        for d in [&game, &layer_a, &layer_b] {
            fs::create_dir_all(d).unwrap();
        }
        let link_dir = prepare_layers(&dirs, &game, &[layer_a.clone(), layer_b.clone()]).unwrap();
        assert_eq!(fs::read_link(link_dir.join("000")).unwrap(), layer_a);
        assert_eq!(fs::read_link(link_dir.join("001")).unwrap(), layer_b);
        assert_eq!(fs::read_link(link_dir.join("game")).unwrap(), game);
        assert!(link_dir.join("upper").is_dir());
        assert!(link_dir.join("work").is_dir());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn overlay_mount_keeps_game_vanilla_captures_overwrite_and_cleans_stale_mounts() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        if !available(&data) {
            return;
        }
        let mods_root = data.join("mods");
        let game = dir.path().join("Skyrim Special Edition");
        write_file(game.join("Data/base.txt"), "vanilla");
        write_file(game.join("Data/keep.txt"), "vanilla-keep");

        let dirs = OverlayDirs::for_game(&mods_root, &game);
        let layer_a = dirs.mod_layer("mod-a");
        let layer_b = dirs.mod_layer("mod-b");
        write_file(layer_a.join("Data/base.txt"), "from-a");
        write_file(layer_a.join("Data/only-a.txt"), "only-a");
        write_file(layer_b.join("Data/base.txt"), "from-b");

        let mounted = mount(&data, &mods_root, &dirs, &game, &[layer_a.clone(), layer_b.clone()]).unwrap();
        assert!(is_overlay_at(&game));
        assert!(is_ours_mounted(&mods_root, &game));
        assert_eq!(fs::read_to_string(game.join("Data/base.txt")).unwrap(), "from-b");
        assert_eq!(fs::read_to_string(game.join("Data/only-a.txt")).unwrap(), "only-a");
        assert_eq!(fs::read_to_string(game.join("Data/keep.txt")).unwrap(), "vanilla-keep");

        write_file(game.join("Data/runtime.log"), "generated");
        fs::write(game.join("Data/keep.txt"), "modified").unwrap();
        assert!(mounted.unmount());

        assert!(!is_overlay_at(&game));
        assert_eq!(fs::read_to_string(game.join("Data/base.txt")).unwrap(), "vanilla");
        assert_eq!(fs::read_to_string(game.join("Data/keep.txt")).unwrap(), "vanilla-keep");
        assert!(!game.join("Data/only-a.txt").exists());
        assert!(!game.join("Data/runtime.log").exists());
        assert_eq!(
            fs::read_to_string(dirs.overwrite().join("Data/runtime.log")).unwrap(),
            "generated"
        );
        assert_eq!(
            fs::read_to_string(dirs.overwrite().join("Data/keep.txt")).unwrap(),
            "modified"
        );

        let leaked = mount(&data, &mods_root, &dirs, &game, &[layer_a]).unwrap();
        let canonical = leaked.game_dir().to_path_buf();
        std::mem::forget(leaked);
        assert!(is_overlay_at(&game));

        // Running game is skipped by stale cleanup.
        assert!(cleanup_stale(&mods_root, |p| p == canonical).is_empty());
        assert!(is_overlay_at(&game));

        // Non-running game is unmounted and its record removed.
        assert!(cleanup_stale(&mods_root, |_| false).is_empty());
        assert!(!is_overlay_at(&game));
        assert!(read_records(&mods_root).is_empty());
    }
}
