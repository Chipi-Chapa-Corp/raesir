use crate::{
    actions, disk_storage, epic, epic_online,
    model::{ActionTarget, LibraryGame, Os},
    steam_control::{Operation, Phase, Progress},
    storage,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

pub const JOURNAL_FILE: &str = "move-journal.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MovePhase {
    Copying,
    Recording,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveJournal {
    pub game_key: String,
    pub store: String,
    pub app_id: String,
    pub title: String,
    pub source: String,
    pub destination: String,
    pub new_parent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_root: Option<String>,
    pub phase: MovePhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDecision {
    NeverStarted,
    FinishCopy,
    Record,
    Lost,
}

pub fn local_install_path(game: &LibraryGame) -> Option<(PathBuf, Option<PathBuf>)> {
    game.installations
        .iter()
        .find(|i| i.os == Os::host() && i.state == "installed" && !i.path.is_empty())
        .map(|i| {
            let lib = (!i.library.is_empty()).then(|| PathBuf::from(&i.library));
            (PathBuf::from(&i.path), lib)
        })
}

pub fn can_move(game: &LibraryGame) -> bool {
    matches!(game.store.as_str(), "steam" | "epic" | "epic_v2")
        && local_install_path(game).is_some()
}

pub fn can_verify(game: &LibraryGame) -> bool {
    matches!(game.store.as_str(), "steam" | "epic" | "epic_v2")
        && local_install_path(game).is_some()
}

pub fn journal_path(data_dir: &Path) -> PathBuf {
    data_dir.join(JOURNAL_FILE)
}

pub fn read_journal(data_dir: &Path) -> Option<MoveJournal> {
    let text = fs::read_to_string(journal_path(data_dir)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_journal(data_dir: &Path, journal: &MoveJournal) -> Result<(), String> {
    storage::write_json(&journal_path(data_dir), journal)
}

pub fn clear_journal(data_dir: &Path) {
    let _ = fs::remove_file(journal_path(data_dir));
}

pub fn validate_journal(j: &MoveJournal) -> Result<(), String> {
    if j.game_key.is_empty() || j.app_id.is_empty() {
        return Err("Missing game identity in move journal.".into());
    }
    let source = Path::new(&j.source);
    let destination = Path::new(&j.destination);
    let parent = Path::new(&j.new_parent);
    if !source.is_absolute() || !destination.is_absolute() || !parent.is_absolute() {
        return Err("Move paths must be absolute.".into());
    }
    if [source, destination, parent]
        .iter()
        .any(|p| p.components().any(|c| c == Component::ParentDir))
    {
        return Err("Move paths cannot contain '..'.".into());
    }
    let Some(name) = source.file_name() else {
        return Err("Invalid source folder name.".into());
    };
    let source_depth = source
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if source_depth < 3 {
        return Err("Source folder is too close to filesystem root.".into());
    }
    if destination != parent.join(name) {
        return Err("Destination must be directly inside the target parent folder.".into());
    }
    if destination == source || parent.starts_with(source) || source.starts_with(destination) {
        return Err("Source and destination folders overlap.".into());
    }
    Ok(())
}

pub fn has_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| match entry.file_type() {
        Ok(ft) if ft.is_dir() => has_files(&entry.path()),
        _ => true,
    })
}

fn remove_empty_tree(dir: &Path) {
    if has_files(dir) {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                remove_empty_tree(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

pub fn decide(j: &MoveJournal) -> MoveDecision {
    match (
        has_files(Path::new(&j.source)),
        has_files(Path::new(&j.destination)),
    ) {
        (true, false) => MoveDecision::NeverStarted,
        (true, true) => MoveDecision::FinishCopy,
        (false, true) => MoveDecision::Record,
        (false, false) => MoveDecision::Lost,
    }
}

pub fn pending_move(data_dir: &Path) -> Option<MoveJournal> {
    let journal = read_journal(data_dir)?;
    if validate_journal(&journal).is_err() {
        clear_journal(data_dir);
        return None;
    }
    Some(journal)
}

pub fn move_install(
    data_dir: &Path,
    game: &LibraryGame,
    new_parent: &Path,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<PathBuf, String> {
    let (source, library_root) =
        local_install_path(game).ok_or("No local installation path found for this game.")?;
    if !source.is_dir() {
        return Err(format!("Install folder not found: {}", source.display()));
    }
    let name = source
        .file_name()
        .ok_or("Install path has no folder name.")?;
    let effective_parent = if game.store == "steam" {
        normalize_steam_target_parent(new_parent)
    } else {
        new_parent.to_path_buf()
    };
    let destination = effective_parent.join(name);
    let journal = MoveJournal {
        game_key: game.key.clone(),
        store: game.store.clone(),
        app_id: game.id.clone(),
        title: game.title.clone(),
        source: source.to_string_lossy().into_owned(),
        destination: destination.to_string_lossy().into_owned(),
        new_parent: effective_parent.to_string_lossy().into_owned(),
        library_root: library_root.map(|p| p.to_string_lossy().into_owned()),
        phase: MovePhase::Copying,
    };
    validate_journal(&journal)?;

    let mut resuming = false;
    if let Some(old) = read_journal(data_dir) {
        if old.game_key == journal.game_key
            && old.source == journal.source
            && old.destination == journal.destination
        {
            resuming = true;
        } else if validate_journal(&old).is_ok()
            && matches!(decide(&old), MoveDecision::FinishCopy | MoveDecision::Record)
        {
            return Err(format!(
                "An interrupted move of {} must finish first.",
                old.title
            ));
        } else {
            clear_journal(data_dir);
        }
    }

    if !resuming && destination.exists() && (destination.is_file() || has_files(&destination)) {
        return Err(format!(
            "{} already exists and is not empty.",
            destination.display()
        ));
    }

    fs::create_dir_all(&effective_parent)
        .map_err(|e| format!("Could not create {}: {e}", effective_parent.display()))?;
    write_journal(data_dir, &journal)?;
    execute_move(data_dir, &journal, resuming, on_progress)
}

pub fn resume_interrupted_move(
    data_dir: &Path,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Option<Result<(String, PathBuf), String>> {
    let journal = pending_move(data_dir)?;
    match decide(&journal) {
        MoveDecision::NeverStarted => {
            remove_empty_tree(Path::new(&journal.destination));
            clear_journal(data_dir);
            None
        }
        MoveDecision::Lost => {
            clear_journal(data_dir);
            Some(Err(format!(
                "Interrupted move of {} could not be recovered (no files found).",
                journal.title
            )))
        }
        MoveDecision::FinishCopy => Some(
            execute_move(data_dir, &journal, true, on_progress)
                .map(|dest| (journal.title.clone(), dest)),
        ),
        MoveDecision::Record => Some(
            finish_move(data_dir, &journal, on_progress)
                .map(|dest| (journal.title.clone(), dest)),
        ),
    }
}

fn execute_move(
    data_dir: &Path,
    journal: &MoveJournal,
    merge: bool,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<PathBuf, String> {
    let source = Path::new(&journal.source);
    let destination = Path::new(&journal.destination);
    on_progress(0, Some("Moving files…".into()));
    if let Err(err) = move_directory_resumable(source, destination, merge, on_progress) {
        if !has_files(destination) {
            remove_empty_tree(destination);
            clear_journal(data_dir);
        }
        return Err(err);
    }
    finish_move(data_dir, journal, on_progress)
}

fn finish_move(
    data_dir: &Path,
    journal: &MoveJournal,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<PathBuf, String> {
    let recording = MoveJournal {
        phase: MovePhase::Recording,
        ..journal.clone()
    };
    let _ = write_journal(data_dir, &recording);
    let source = Path::new(&journal.source);
    if has_files(source) {
        return Err(format!(
            "Some files could not be moved out of {}.",
            source.display()
        ));
    }
    if source.exists() {
        fs::remove_dir_all(source)
            .map_err(|e| format!("Moved files, but could not remove old folder: {e}"))?;
    }
    on_progress(99, Some("Updating library metadata…".into()));
    record_moved_location(journal)?;
    clear_journal(data_dir);
    on_progress(100, Some("Moved".into()));
    Ok(PathBuf::from(&journal.destination))
}

fn move_directory_resumable(
    source: &Path,
    destination: &Path,
    merge: bool,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<(), String> {
    if !merge {
        if destination.is_dir() {
            fs::remove_dir(destination)
                .map_err(|e| format!("{} already exists: {e}", destination.display()))?;
        }
        if fs::rename(source, destination).is_ok() {
            on_progress(95, Some("Moved on same drive".into()));
            return Ok(());
        }
    }
    let total_bytes = disk_storage::dir_size(source).max(1);
    let mut moved_bytes = 0u64;
    move_files_recursive(source, destination, total_bytes, &mut moved_bytes, on_progress)
        .map_err(|e| format!("Move interrupted: {e}"))
}

fn move_files_recursive(
    source: &Path,
    destination: &Path,
    total_bytes: u64,
    moved_bytes: &mut u64,
    on_progress: &dyn Fn(u8, Option<String>),
) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            move_files_recursive(&from, &to, total_bytes, moved_bytes, on_progress)?;
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if fs::rename(&from, &to).is_err() {
            if ft.is_symlink() {
                #[cfg(unix)]
                {
                    let target = fs::read_link(&from)?;
                    let _ = fs::remove_file(&to);
                    std::os::unix::fs::symlink(target, &to)?;
                    fs::remove_file(&from)?;
                }
            } else {
                let mut temp = tempfile::NamedTempFile::new_in(destination)?;
                let mut reader = fs::File::open(&from)?;
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let n = reader.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    temp.write_all(&buf[..n])?;
                }
                temp.as_file().sync_all()?;
                if let Ok(meta) = fs::metadata(&from) {
                    let _ = fs::set_permissions(temp.path(), meta.permissions());
                }
                temp.persist(&to).map_err(|e| e.error)?;
                remove_file_clearing_readonly(&from)?;
            }
        }
        *moved_bytes = moved_bytes.saturating_add(size);
        let pct = ((*moved_bytes as u128 * 95) / total_bytes as u128).min(95) as u8;
        on_progress(pct, None);
    }
    Ok(())
}

fn remove_file_clearing_readonly(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let mut perms = fs::metadata(path)?.permissions();
            if !perms.readonly() {
                return Err(err);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
            fs::remove_file(path)
        }
    }
}

fn normalize_steam_target_parent(chosen: &Path) -> PathBuf {
    if chosen.file_name().is_some_and(|n| n == "common")
        && chosen
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "steamapps")
    {
        return chosen.to_path_buf();
    }
    if chosen.file_name().is_some_and(|n| n == "steamapps") {
        return chosen.join("common");
    }
    if chosen.join("steamapps").is_dir() {
        return chosen.join("steamapps/common");
    }
    chosen.to_path_buf()
}

fn record_moved_location(journal: &MoveJournal) -> Result<(), String> {
    match journal.store.as_str() {
        "steam" => record_steam_move(journal),
        "epic" => record_epic_move(journal),
        _ => Ok(()),
    }
}

fn record_steam_move(journal: &MoveJournal) -> Result<(), String> {
    let Some(old_lib) = journal.library_root.as_deref().map(Path::new) else {
        return Ok(());
    };
    let manifest_name = format!("appmanifest_{}.acf", journal.app_id);
    let old_manifest = old_lib.join(&manifest_name);
    if !old_manifest.is_file() {
        return Ok(());
    }
    let dest_parent = Path::new(&journal.new_parent);
    let target_steamapps = if dest_parent.file_name().is_some_and(|n| n == "common")
        && dest_parent
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "steamapps")
    {
        dest_parent.parent().unwrap().to_path_buf()
    } else {
        return Ok(());
    };
    if target_steamapps == old_lib {
        return Ok(());
    }
    fs::create_dir_all(&target_steamapps).map_err(|e| e.to_string())?;
    let new_manifest = target_steamapps.join(&manifest_name);
    let bytes = fs::read(&old_manifest).map_err(|e| e.to_string())?;
    fs::write(&new_manifest, &bytes).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&old_manifest);
    Ok(())
}

fn record_epic_move(journal: &MoveJournal) -> Result<(), String> {
    if let Some(legendary) = epic_online::binary() {
        let mut cmd = Command::new(legendary);
        cmd.args([
            "move",
            &journal.app_id,
            &journal.new_parent,
            "--skip-move",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        if let Some(profile) = &journal.library_root {
            cmd.env("LEGENDARY_CONFIG_PATH", profile);
        }
        if let Ok(output) = cmd.output()
            && output.status.success()
        {
            return Ok(());
        }
    }
    // Direct fallback: update installed.json in matching local Legendary profile.
    let profiles: Vec<PathBuf> = journal
        .library_root
        .iter()
        .map(PathBuf::from)
        .chain(
            epic::local_sources()
                .into_iter()
                .filter(|s| s.kind == "legendary")
                .map(|s| PathBuf::from(s.path)),
        )
        .collect();
    for profile in profiles {
        let installed_path = profile.join("installed.json");
        let Ok(text) = fs::read_to_string(&installed_path) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(entry) = value
            .as_object_mut()
            .and_then(|obj| obj.get_mut(&journal.app_id))
            .and_then(|v| v.as_object_mut())
        {
            entry.insert(
                "install_path".into(),
                serde_json::Value::String(journal.destination.clone()),
            );
            storage::write_json(&installed_path, &value)?;
            return Ok(());
        }
    }
    Ok(())
}

pub fn verify_game(
    game: &LibraryGame,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<String, String> {
    let (install_dir, library_root) =
        local_install_path(game).ok_or("No local installation found to verify.")?;
    if !install_dir.is_dir() {
        return Err(format!(
            "Install folder is missing: {}",
            install_dir.display()
        ));
    }
    match game.store.as_str() {
        "steam" => {
            let url = format!("steam://validate/{}", game.id);
            on_progress(15, Some("Opening Steam file verification…".into()));
            actions::dispatch(&ActionTarget::Url { url })?;
            on_progress(100, Some("Verification started in Steam".into()));
            Ok("Started file verification in Steam.".into())
        }
        "epic" => {
            if let Some(legendary) = epic_online::binary() {
                return verify_with_legendary(
                    &legendary,
                    &game.id,
                    library_root.as_deref(),
                    on_progress,
                );
            }
            verify_local_files(&install_dir, on_progress)
        }
        "epic_v2" => verify_local_files(&install_dir, on_progress),
        _ => Err("File verification is not supported for this store.".into()),
    }
}

fn verify_with_legendary(
    legendary: &Path,
    app_id: &str,
    profile: Option<&Path>,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<String, String> {
    on_progress(0, Some("Verifying with Legendary…".into()));
    let mut cmd = Command::new(legendary);
    cmd.args(["verify", app_id])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(profile) = profile {
        cmd.env("LEGENDARY_CONFIG_PATH", profile);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not run Legendary verify: {e}"))?;
    if let Some(stderr) = child.stderr.take() {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(pct) = crate::downloads::parse_progress(&line) {
                on_progress(pct, Some(format!("Verifying {pct}%")));
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        on_progress(100, Some("All files verified".into()));
        Ok("All game files verified.".into())
    } else {
        Err("Verification reported missing or corrupted files.".into())
    }
}

fn verify_local_files(
    install_dir: &Path,
    on_progress: &dyn Fn(u8, Option<String>),
) -> Result<String, String> {
    let mut files = Vec::new();
    let mut stack = vec![install_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(m) = fs::symlink_metadata(&p) {
                if m.is_dir() {
                    stack.push(p);
                } else if m.is_file() {
                    files.push((p, m.len()));
                }
            }
        }
    }
    if files.is_empty() {
        return Err("Install directory contains no files.".into());
    }
    let total = files.len();
    let mut buf = vec![0u8; 256 * 1024];
    for (idx, (path, _)) in files.iter().enumerate() {
        let mut f = fs::File::open(path)
            .map_err(|e| format!("Unreadable file {}: {e}", path.display()))?;
        while f
            .read(&mut buf)
            .map_err(|e| format!("Read error in {}: {e}", path.display()))?
            > 0
        {}
        let pct = (((idx + 1) * 100) / total).min(99) as u8;
        on_progress(pct, Some(format!("Verifying {}/{} files", idx + 1, total)));
    }
    on_progress(100, Some(format!("Verified {total} files")));
    Ok(format!("Verified {total} files with no read errors."))
}

#[derive(Default)]
pub struct MaintenanceManager {
    jobs: Arc<Mutex<HashMap<String, Progress>>>,
}

impl MaintenanceManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> HashMap<String, Progress> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn has_active(&self) -> bool {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(Progress::active)
    }

    pub fn finish(&self) {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, p| p.phase != Phase::Complete);
    }

    pub fn dismiss_failed(&self, seen: &HashMap<String, Progress>) {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key, progress| {
                progress.phase != Phase::Failed || seen.get(key) != Some(progress)
            });
    }

    pub fn run_move(
        &self,
        data_dir: &Path,
        game: &LibraryGame,
        new_parent: &Path,
    ) -> Result<PathBuf, String> {
        if !can_move(game) {
            return Err("Moving installations is not supported for this game.".into());
        }
        let key = game.key.clone();
        {
            let mut map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if map.get(&key).is_some_and(Progress::active) {
                return Err("An operation is already running for this game.".into());
            }
            let mut progress = Progress::starting(Operation::Move);
            progress.controllable = false;
            progress.phase = Phase::Downloading;
            progress.percent = Some(0);
            progress.detail = Some("Preparing move…".into());
            map.insert(key.clone(), progress);
        }
        let jobs = self.jobs.clone();
        let result = move_install(data_dir, game, new_parent, &|pct, detail| {
            let mut map = jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = map.get_mut(&key) {
                p.phase = if pct >= 99 {
                    Phase::Installing
                } else {
                    Phase::Downloading
                };
                p.percent = Some(pct);
                p.detail = detail;
            }
        });
        {
            let mut map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = map.get_mut(&key) {
                match &result {
                    Ok(_) => {
                        p.phase = Phase::Complete;
                        p.percent = Some(100);
                        p.detail = Some("Moved".into());
                    }
                    Err(err) => {
                        p.phase = Phase::Failed;
                        p.detail = Some(err.clone());
                    }
                }
            }
        }
        result
    }

    pub fn run_verify(&self, game: &LibraryGame) -> Result<String, String> {
        if !can_verify(game) {
            return Err("File verification is not supported for this game.".into());
        }
        let key = game.key.clone();
        {
            let mut map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if map.get(&key).is_some_and(Progress::active) {
                return Err("An operation is already running for this game.".into());
            }
            let mut progress = Progress::starting(Operation::Verify);
            progress.controllable = false;
            progress.phase = Phase::Downloading;
            progress.percent = Some(0);
            progress.detail = Some("Verifying files…".into());
            map.insert(key.clone(), progress);
        }
        let jobs = self.jobs.clone();
        let result = verify_game(game, &|pct, detail| {
            let mut map = jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = map.get_mut(&key) {
                p.phase = Phase::Downloading;
                p.percent = Some(pct);
                p.detail = detail;
            }
        });
        {
            let mut map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = map.get_mut(&key) {
                match &result {
                    Ok(msg) => {
                        p.phase = Phase::Complete;
                        p.percent = Some(100);
                        p.detail = Some(msg.clone());
                    }
                    Err(err) => {
                        p.phase = Phase::Failed;
                        p.detail = Some(err.clone());
                    }
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Installation;

    #[test]
    fn move_journal_validates_decides_and_resumes_interrupted_move() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let old_lib = dir.path().join("lib1/steamapps");
        let new_lib = dir.path().join("lib2/steamapps");
        let source = old_lib.join("common/Portal");
        let dest_parent = new_lib.join("common");
        let dest = dest_parent.join("Portal");

        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::create_dir_all(&dest_parent).unwrap();
        fs::write(source.join("a.bin"), b"alpha").unwrap();
        fs::write(source.join("sub/b.bin"), b"beta").unwrap();
        fs::write(old_lib.join("appmanifest_400.acf"), "\"AppState\" {}").unwrap();

        // Simulate crash midway: a.bin moved to dest, sub/b.bin still in source.
        fs::create_dir_all(&dest).unwrap();
        fs::rename(source.join("a.bin"), dest.join("a.bin")).unwrap();

        let journal = MoveJournal {
            game_key: "steam:400".into(),
            store: "steam".into(),
            app_id: "400".into(),
            title: "Portal".into(),
            source: source.to_string_lossy().into_owned(),
            destination: dest.to_string_lossy().into_owned(),
            new_parent: dest_parent.to_string_lossy().into_owned(),
            library_root: Some(old_lib.to_string_lossy().into_owned()),
            phase: MovePhase::Copying,
        };
        assert!(validate_journal(&journal).is_ok());
        assert_eq!(decide(&journal), MoveDecision::FinishCopy);
        write_journal(&data, &journal).unwrap();

        let resumed = resume_interrupted_move(&data, &|_, _| {}).unwrap().unwrap();
        assert_eq!(resumed.0, "Portal");
        assert_eq!(resumed.1, dest);
        assert!(!source.exists());
        assert_eq!(fs::read(dest.join("a.bin")).unwrap(), b"alpha");
        assert_eq!(fs::read(dest.join("sub/b.bin")).unwrap(), b"beta");
        assert!(new_lib.join("appmanifest_400.acf").is_file());
        assert!(!old_lib.join("appmanifest_400.acf").exists());
        assert!(read_journal(&data).is_none());
    }

    #[test]
    fn move_journal_rejects_overlapping_and_shallow_paths() {
        let bad_overlap = MoveJournal {
            game_key: "epic:x".into(),
            store: "epic".into(),
            app_id: "x".into(),
            title: "X".into(),
            source: "/mnt/games/Control".into(),
            destination: "/mnt/games/Control/sub/Control".into(),
            new_parent: "/mnt/games/Control/sub".into(),
            library_root: None,
            phase: MovePhase::Copying,
        };
        assert!(validate_journal(&bad_overlap).is_err());

        let bad_shallow = MoveJournal {
            source: "/games/Control".into(),
            destination: "/other/Control".into(),
            new_parent: "/other".into(),
            ..bad_overlap
        };
        assert!(validate_journal(&bad_shallow).is_err());
    }

    #[test]
    fn move_epic_updates_installed_json_and_verify_local_files_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let profile = dir.path().join("legendary");
        let source = dir.path().join("old/Control");
        let target_parent = dir.path().join("new_drive");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&profile).unwrap();
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target_parent).unwrap();
        fs::write(source.join("game.exe"), b"executable").unwrap();
        fs::write(
            profile.join("installed.json"),
            serde_json::json!({
                "ControlApp": {
                    "install_path": source.to_string_lossy()
                }
            })
            .to_string(),
        )
        .unwrap();

        let game = crate::catalog::entry(
            "epic",
            "ControlApp",
            "Control",
            vec![Installation {
                library: profile.to_string_lossy().into_owned(),
                path: source.to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "Heroic",
        );
        let moved = move_install(&data, &game, &target_parent, &|_, _| {}).unwrap();
        assert_eq!(moved, target_parent.join("Control"));
        assert!(moved.join("game.exe").is_file());
        assert!(!source.exists());

        let updated: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(profile.join("installed.json")).unwrap())
                .unwrap();
        assert_eq!(
            updated["ControlApp"]["install_path"].as_str(),
            Some(moved.to_string_lossy().as_ref())
        );

        let verify_msg = verify_local_files(&moved, &|_, _| {}).unwrap();
        assert!(verify_msg.contains("1 files"));
    }

    #[test]
    fn maintenance_manager_tracks_move_and_verify_progress_and_dismisses_failures() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let source = dir.path().join("old/Hades");
        let target_parent = dir.path().join("new_drive");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target_parent).unwrap();
        fs::write(source.join("hades.bin"), b"123456").unwrap();

        let game = crate::catalog::entry(
            "epic_v2",
            "hades",
            "Hades",
            vec![Installation {
                library: String::new(),
                path: source.to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "Epic Games v2",
        );
        let mgr = MaintenanceManager::new();
        let dest = mgr.run_move(&data, &game, &target_parent).unwrap();
        assert_eq!(dest, target_parent.join("Hades"));
        let snap = mgr.snapshot();
        assert_eq!(snap[&game.key].operation, Operation::Move);
        assert_eq!(snap[&game.key].phase, Phase::Complete);
        assert_eq!(snap[&game.key].percent, Some(100));
        assert!(!mgr.has_active());
        mgr.finish();
        assert!(mgr.snapshot().is_empty());

        let moved_game = crate::catalog::entry(
            "epic_v2",
            "hades",
            "Hades",
            vec![Installation {
                library: String::new(),
                path: dest.to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "Epic Games v2",
        );
        let verified = mgr.run_verify(&moved_game).unwrap();
        assert!(verified.contains("1 files"));
        assert_eq!(mgr.snapshot()[&moved_game.key].operation, Operation::Verify);
        assert_eq!(mgr.snapshot()[&moved_game.key].phase, Phase::Complete);

        let missing_game = crate::catalog::entry(
            "epic_v2",
            "gone",
            "Gone",
            vec![Installation {
                library: String::new(),
                path: dir.path().join("missing/folder").to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "Epic Games v2",
        );
        assert!(mgr.run_verify(&missing_game).is_err());
        let failed = mgr.snapshot();
        assert_eq!(failed[&missing_game.key].phase, Phase::Failed);
        mgr.dismiss_failed(&failed);
        assert!(!mgr.snapshot().contains_key(&missing_game.key));
    }
}
