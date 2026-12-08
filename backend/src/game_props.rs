use crate::{
    model::{LibraryGame, Os, Report},
    platform, steam, vdf,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameProperties {
    pub install_path: Option<String>,
    pub size_bytes: Option<u64>,
    pub build_id: Option<String>,
    pub branch: Option<String>,
    pub cloud_status: Option<String>,
    pub launch_options: Option<String>,
    pub can_edit_launch_options: bool,
    pub can_verify: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamNote {
    pub title: String,
    pub content: String,
    pub updated: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameNotes {
    pub local_text: String,
    pub steam_notes: Vec<SteamNote>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameCapture {
    pub path: String,
    pub thumbnail: Option<String>,
    pub title: String,
    pub timestamp: u64,
    pub video: bool,
}

pub fn load_properties(game: &LibraryGame, report: &Report) -> GameProperties {
    let install = game
        .installations
        .iter()
        .find(|i| i.os == report.host_os && i.state == "installed")
        .or_else(|| {
            game.installations
                .iter()
                .find(|i| i.state == "installed")
        });
    let mut props = GameProperties {
        install_path: install.map(|i| i.path.clone()),
        ..Default::default()
    };

    if game.store == "steam" {
        if let Some(manifest) = steam_manifest(game, report) {
            props.size_bytes = manifest.size_bytes;
            props.build_id = manifest.build_id;
            props.branch = manifest.branch;
        }
        props.cloud_status = steam_cloud_status(&game.id, report);
        props.launch_options = steam::userdata::launch_options(report, &game.id);
        props.can_edit_launch_options =
            steam_client_root(report).is_some() && game.id.parse::<u32>().is_ok();
        props.can_verify = install.is_some_and(|i| i.os == Os::host())
            && game.id.parse::<u32>().is_ok();
    } else if let Some(inst) = install {
        props.size_bytes = bounded_dir_size(Path::new(&inst.path), 12_000);
    }

    props
}

pub fn save_launch_options(
    game: &LibraryGame,
    report: &Report,
    options: &str,
) -> Result<(), String> {
    if game.store != "steam" {
        return Err("Launch options editing is only supported for Steam games.".into());
    }
    let appid = game
        .id
        .parse::<u32>()
        .map_err(|_| "Invalid Steam app ID.".to_owned())?;
    let root = steam_client_root(report)
        .ok_or_else(|| "Steam client installation was not found.".to_owned())?;
    let trimmed = options.trim();
    let value = (!trimmed.is_empty()).then(|| trimmed.to_owned());
    crate::mods::steam::set_launch_options(&root, appid, value)
}

pub fn verify_url(game: &LibraryGame) -> Option<String> {
    (game.store == "steam" && game.id.bytes().all(|b| b.is_ascii_digit()) && !game.id.is_empty())
        .then(|| format!("steam://validate/{}", game.id))
}

struct SteamManifestInfo {
    size_bytes: Option<u64>,
    build_id: Option<String>,
    branch: Option<String>,
}

fn steam_manifest(game: &LibraryGame, report: &Report) -> Option<SteamManifestInfo> {
    let mut dirs = Vec::new();
    for inst in &game.installations {
        let p = PathBuf::from(&inst.library);
        dirs.push(p.join("steamapps"));
        dirs.push(p);
    }
    for lib in &report.libraries {
        let p = PathBuf::from(&lib.path);
        dirs.push(p.join("steamapps"));
        dirs.push(p);
    }
    let filename = format!("appmanifest_{}.acf", game.id);
    for dir in dirs {
        let path = dir.join(&filename);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some(info) = parse_steam_manifest(&text) {
            return Some(info);
        }
    }
    None
}

fn parse_steam_manifest(text: &str) -> Option<SteamManifestInfo> {
    let parsed = vdf::parse(text).ok()?;
    let state = parsed.get("AppState")?;
    let size_bytes = state
        .field("SizeOnDisk")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| n > 0);
    let build_id = state
        .field("buildid")
        .filter(|s| !s.is_empty() && *s != "0")
        .map(str::to_owned);
    let branch = state
        .get("UserConfig")
        .and_then(|u| u.field("betakey"))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| Some("Default".into()));
    Some(SteamManifestInfo {
        size_bytes,
        build_id,
        branch,
    })
}

fn steam_cloud_status(appid: &str, report: &Report) -> Option<String> {
    for (_, userdata) in steam::userdata::userdata_dirs(report) {
        let path = userdata.join(appid).join("remotecache.vdf");
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some(summary) = parse_remotecache(&text) {
            return Some(summary);
        }
    }
    None
}

fn parse_remotecache(text: &str) -> Option<String> {
    let parsed = vdf::parse(text).ok()?;
    let entries = parsed.entries()?.first()?.1.entries()?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut pending = 0usize;
    for (_, val) in entries {
        if let Some(size) = val.field("size").and_then(|s| s.parse::<u64>().ok()) {
            files += 1;
            bytes = bytes.saturating_add(size);
            if val.field("syncstate").is_some_and(|s| s != "1") {
                pending += 1;
            }
        }
    }
    if files == 0 {
        return None;
    }
    let state = if pending == 0 { "Synced" } else { "Pending sync" };
    Some(format!(
        "{state} · {files} {} · {}",
        if files == 1 { "file" } else { "files" },
        format_bytes(bytes)
    ))
}

fn steam_client_root(report: &Report) -> Option<PathBuf> {
    let mut sources = platform::local_sources();
    sources.extend(report.libraries.iter().cloned());
    for source in sources {
        if source.os != Os::host() {
            continue;
        }
        let mut root = PathBuf::from(source.path);
        if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("steamapps"))
        {
            root.pop();
        }
        if crate::steam_control::client_library_path(&root).is_some() {
            return Some(root);
        }
    }
    None
}

fn bounded_dir_size(root: &Path, max_entries: usize) -> Option<u64> {
    if !root.is_dir() {
        return None;
    }
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > max_entries {
                return None;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    (total > 0).then_some(total)
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn note_path(game: &LibraryGame, notes_root: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    game.key.hash(&mut hasher);
    notes_root.join(format!("{:016x}.txt", hasher.finish()))
}

pub fn load_notes(game: &LibraryGame, report: &Report, notes_root: &Path) -> GameNotes {
    let local_text = fs::read_to_string(note_path(game, notes_root)).unwrap_or_default();
    let steam_notes = if game.store == "steam" {
        read_steam_notes(&game.id, report)
    } else {
        Vec::new()
    };
    GameNotes {
        local_text,
        steam_notes,
    }
}

pub fn save_note(game: &LibraryGame, text: &str, notes_root: &Path) -> Result<(), String> {
    let path = note_path(game, notes_root);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    fs::create_dir_all(notes_root).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(notes_root).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut temp, text.as_bytes()).map_err(|e| e.to_string())?;
    temp.persist(&path).map_err(|e| e.error.to_string())?;
    Ok(())
}

fn read_steam_notes(appid: &str, report: &Report) -> Vec<SteamNote> {
    for (_, userdata) in steam::userdata::userdata_dirs(report) {
        let path = userdata.join("2371090/remote").join(format!("notes_{appid}"));
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let notes = parse_steam_notes_json(&text);
        if !notes.is_empty() {
            return notes;
        }
    }
    Vec::new()
}

fn parse_steam_notes_json(text: &str) -> Vec<SteamNote> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(items) = value["notes"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let content = strip_bbcode(item["content"].as_str()?);
            let title = item["title"].as_str().unwrap_or("").trim().to_owned();
            if content.is_empty() && title.is_empty() {
                return None;
            }
            let updated = item["time_modified"].as_u64().unwrap_or(0);
            Some(SteamNote {
                title,
                content,
                updated,
            })
        })
        .collect()
}

fn strip_bbcode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '[' => in_tag = true,
            ']' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

pub fn scan_captures(game: &LibraryGame, report: &Report) -> Vec<GameCapture> {
    let mut captures = Vec::new();
    let mut seen = BTreeSet::new();

    if game.store == "steam" {
        for (_, userdata) in steam::userdata::userdata_dirs(report) {
            let vdf_path = userdata.join("760/screenshots.vdf");
            let remote_root = userdata.join("760/remote");
            if let Ok(text) = fs::read_to_string(&vdf_path) {
                for cap in parse_screenshots_vdf(&text, &game.id, &remote_root) {
                    if seen.insert(cap.path.clone()) {
                        captures.push(cap);
                    }
                }
            }
            let folder = remote_root.join(&game.id).join("screenshots");
            if let Ok(entries) = fs::read_dir(&folder) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !is_image_file(&path) {
                        continue;
                    }
                    let path_str = path.to_string_lossy().into_owned();
                    if !seen.insert(path_str.clone()) {
                        continue;
                    }
                    let thumb = path
                        .file_name()
                        .map(|n| folder.join("thumbnails").join(n))
                        .filter(|p| p.is_file())
                        .map(|p| p.to_string_lossy().into_owned());
                    let ts = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    captures.push(GameCapture {
                        path: path_str,
                        thumbnail: thumb,
                        title: "Screenshot".into(),
                        timestamp: ts,
                        video: false,
                    });
                }
            }
            let clips_dir = userdata.join("gamerecordings/clips");
            if let Ok(entries) = fs::read_dir(&clips_dir) {
                let needle = format!("_{}_", game.id);
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !name.contains(&needle) {
                        continue;
                    }
                    let clip_dir = entry.path();
                    let thumb = clip_dir
                        .join("thumbnail.jpg")
                        .is_file()
                        .then(|| clip_dir.join("thumbnail.jpg").to_string_lossy().into_owned());
                    let path_str = clip_dir.to_string_lossy().into_owned();
                    if !seen.insert(path_str.clone()) {
                        continue;
                    }
                    let ts = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    captures.push(GameCapture {
                        path: path_str,
                        thumbnail: thumb,
                        title: "Steam Clip".into(),
                        timestamp: ts,
                        video: true,
                    });
                }
            }
        }
    }

    captures.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    captures.truncate(24);
    captures
}

fn parse_screenshots_vdf(text: &str, appid: &str, remote_root: &Path) -> Vec<GameCapture> {
    let Ok(parsed) = vdf::parse(text) else {
        return Vec::new();
    };
    let Some(app_entries) = parsed
        .get("screenshots")
        .and_then(|s| s.get(appid))
        .and_then(vdf::Value::entries)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (_, shot) in app_entries {
        let Some(filename) = shot.field("filename") else {
            continue;
        };
        let full = remote_root.join(appid).join("screenshots").join(
            filename
                .strip_prefix("screenshots/")
                .unwrap_or(filename),
        );
        if !full.is_file() {
            continue;
        }
        let thumb = shot
            .field("thumbnail")
            .map(|t| remote_root.join(appid).join(t))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned());
        let caption = shot
            .field("caption")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Screenshot")
            .trim()
            .to_owned();
        let timestamp = shot
            .field("creation")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        out.push(GameCapture {
            path: full.to_string_lossy().into_owned(),
            thumbnail: thumb,
            title: caption,
            timestamp,
            video: false,
        });
    }
    out
}

fn is_image_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_manifest_size_build_and_branch() {
        let acf = r#"
            "AppState"
            {
                "appid" "1245620"
                "SizeOnDisk" "73443940352"
                "buildid" "15824100"
                "UserConfig"
                {
                    "betakey" "beta_test"
                }
            }
        "#;
        let info = parse_steam_manifest(acf).unwrap();
        assert_eq!(info.size_bytes, Some(73443940352));
        assert_eq!(info.build_id.as_deref(), Some("15824100"));
        assert_eq!(info.branch.as_deref(), Some("beta_test"));
    }

    #[test]
    fn parses_remotecache_summary() {
        let vdf = r#"
            "1245620"
            {
                "ER0000.sl2"
                {
                    "size" "29360128"
                    "syncstate" "1"
                }
                "profile.dat"
                {
                    "size" "1048576"
                    "syncstate" "1"
                }
            }
        "#;
        assert_eq!(
            parse_remotecache(vdf).as_deref(),
            Some("Synced · 2 files · 29.0 MB")
        );
    }

    #[test]
    fn parses_steam_notes_and_strips_bbcode() {
        let json = r#"{
            "notes": [
                {
                    "title": "Boss checklist",
                    "content": "[p]Bring [b]Fingerslayer Blade[/b] to Ranni.[/p]",
                    "time_modified": 1700000000
                }
            ]
        }"#;
        let notes = parse_steam_notes_json(json);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "Boss checklist");
        assert_eq!(notes[0].content, "Bring Fingerslayer Blade to Ranni.");
    }

    #[test]
    fn saves_and_reloads_local_note() {
        let dir = tempfile::tempdir().unwrap();
        let game = LibraryGame {
            key: "steam:1245620".into(),
            store: "steam".into(),
            id: "1245620".into(),
            title: "Elden Ring".into(),
            in_library: true,
            game_pass: false,
            game_pass_only: false,
            is_demo: false,
            installations: Vec::new(),
            client: "Steam".into(),
            client_os: Vec::new(),
            xbox_console_only: false,
            ferestre_unsupported_package: false,
            ferestre_pc_package: false,
            ferestre_test: None,
            cover: None,
            launch: None,
            library: None,
            install: None,
            store_page: None,
            uninstall: None,
            source: String::new(),
            is_game: Some(true),
            mods: None,
            modded_launch: false,
            steam_play_history: None,
            metadata_steam_appid: None,
            metadata_launchbox_url: None,
        };
        let report = Report {
            host_os: Os::Linux,
            games: Vec::new(),
            libraries: Vec::new(),
            volumes: Vec::new(),
            linux_systems: Vec::new(),
            warnings: Vec::new(),
            owned_account: None,
            owned_source: String::new(),
            epic: Default::default(),
            ea: Default::default(),
            catalog: Vec::new(),
            scanned_at: 0,
        };
        save_note(&game, "Check Nokron first.", dir.path()).unwrap();
        let loaded = load_notes(&game, &report, dir.path());
        assert_eq!(loaded.local_text, "Check Nokron first.");
        save_note(&game, "   ", dir.path()).unwrap();
        let cleared = load_notes(&game, &report, dir.path());
        assert!(cleared.local_text.is_empty());
    }
}
