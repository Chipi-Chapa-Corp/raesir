use crate::{
    artwork,
    model::{ActionTarget, LibraryGame, Report},
    sideload, steam,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamSyncReport {
    pub accounts_synced: usize,
    pub shortcuts_added: usize,
    pub shortcuts_updated: usize,
    pub covers_written: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SteamShortcut {
    pub appid: u32,
    pub app_name: String,
    pub exe: String,
    pub start_dir: String,
    pub icon: String,
    pub shortcut_path: String,
    pub launch_options: String,
    pub is_hidden: u32,
    pub allow_desktop_config: u32,
    pub allow_overlay: u32,
    pub open_vr: u32,
    pub devkit: u32,
    pub devkit_game_id: String,
    pub devkit_override_app_id: u32,
    pub last_play_time: u32,
    pub flatpak_app_id: String,
    pub tags: Vec<String>,
}

impl SteamShortcut {
    pub fn new(
        app_name: String,
        exe: String,
        start_dir: String,
        launch_options: String,
        tags: Vec<String>,
    ) -> Self {
        let appid = compute_shortcut_appid(&exe, &app_name);
        Self {
            appid,
            app_name,
            exe,
            start_dir,
            icon: String::new(),
            shortcut_path: String::new(),
            launch_options,
            is_hidden: 0,
            allow_desktop_config: 1,
            allow_overlay: 1,
            open_vr: 0,
            devkit: 0,
            devkit_game_id: String::new(),
            devkit_override_app_id: 0,
            last_play_time: 0,
            flatpak_app_id: String::new(),
            tags,
        }
    }
}

pub fn compute_shortcut_appid(exe: &str, app_name: &str) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in exe.as_bytes().iter().chain(app_name.as_bytes()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    (!crc) | 0x8000_0000
}

pub fn parse_shortcuts_vdf(bytes: &[u8]) -> Result<Vec<SteamShortcut>, String> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut cursor = 0usize;
    let root = read_map(bytes, &mut cursor)?;
    let Some(VdfVal::Map(shortcuts)) = root
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("shortcuts"))
        .map(|(_, v)| v)
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (_, val) in shortcuts {
        let VdfVal::Map(fields) = val else {
            continue;
        };
        let get_str = |name: &str| -> String {
            fields
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .and_then(|(_, v)| match v {
                    VdfVal::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        let get_u32 = |name: &str, default: u32| -> u32 {
            fields
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .and_then(|(_, v)| match v {
                    VdfVal::U32(n) => Some(*n),
                    _ => None,
                })
                .unwrap_or(default)
        };
        let tags = fields
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("tags"))
            .and_then(|(_, v)| match v {
                VdfVal::Map(map) => Some(
                    map.iter()
                        .filter_map(|(_, tv)| match tv {
                            VdfVal::Str(s) if !s.is_empty() => Some(s.clone()),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        let app_name = get_str("AppName");
        let exe = get_str("Exe");
        let appid = get_u32("appid", compute_shortcut_appid(&exe, &app_name));
        out.push(SteamShortcut {
            appid,
            app_name,
            exe,
            start_dir: get_str("StartDir"),
            icon: get_str("icon"),
            shortcut_path: get_str("ShortcutPath"),
            launch_options: get_str("LaunchOptions"),
            is_hidden: get_u32("IsHidden", 0),
            allow_desktop_config: get_u32("AllowDesktopConfig", 1),
            allow_overlay: get_u32("AllowOverlay", 1),
            open_vr: get_u32("OpenVR", 0),
            devkit: get_u32("Devkit", 0),
            devkit_game_id: get_str("DevkitGameID"),
            devkit_override_app_id: get_u32("DevkitOverrideAppID", 0),
            last_play_time: get_u32("LastPlayTime", 0),
            flatpak_app_id: get_str("FlatpakAppID"),
            tags,
        });
    }
    Ok(out)
}

pub fn serialize_shortcuts_vdf(shortcuts: &[SteamShortcut]) -> Vec<u8> {
    let mut out = Vec::with_capacity(shortcuts.len() * 256 + 16);
    out.push(0x00);
    write_cstr(&mut out, "shortcuts");
    for (idx, s) in shortcuts.iter().enumerate() {
        out.push(0x00);
        write_cstr(&mut out, &idx.to_string());
        write_u32(&mut out, "appid", s.appid);
        write_str(&mut out, "AppName", &s.app_name);
        write_str(&mut out, "Exe", &s.exe);
        write_str(&mut out, "StartDir", &s.start_dir);
        write_str(&mut out, "icon", &s.icon);
        write_str(&mut out, "ShortcutPath", &s.shortcut_path);
        write_str(&mut out, "LaunchOptions", &s.launch_options);
        write_u32(&mut out, "IsHidden", s.is_hidden);
        write_u32(&mut out, "AllowDesktopConfig", s.allow_desktop_config);
        write_u32(&mut out, "AllowOverlay", s.allow_overlay);
        write_u32(&mut out, "OpenVR", s.open_vr);
        write_u32(&mut out, "Devkit", s.devkit);
        write_str(&mut out, "DevkitGameID", &s.devkit_game_id);
        write_u32(&mut out, "DevkitOverrideAppID", s.devkit_override_app_id);
        write_u32(&mut out, "LastPlayTime", s.last_play_time);
        write_str(&mut out, "FlatpakAppID", &s.flatpak_app_id);
        out.push(0x00);
        write_cstr(&mut out, "tags");
        for (ti, tag) in s.tags.iter().enumerate() {
            write_str(&mut out, &ti.to_string(), tag);
        }
        out.push(0x08);
        out.push(0x08);
    }
    out.push(0x08);
    out.push(0x08);
    out
}

enum VdfVal {
    Map(Vec<(String, VdfVal)>),
    Str(String),
    U32(u32),
}

fn read_cstr(bytes: &[u8], cursor: &mut usize) -> Result<String, String> {
    let start = *cursor;
    let rel = bytes[start..]
        .iter()
        .position(|&b| b == 0)
        .ok_or("Unterminated string in shortcuts.vdf")?;
    *cursor = start + rel + 1;
    Ok(String::from_utf8_lossy(&bytes[start..start + rel]).into_owned())
}

fn read_map(bytes: &[u8], cursor: &mut usize) -> Result<Vec<(String, VdfVal)>, String> {
    let mut entries = Vec::new();
    while *cursor < bytes.len() {
        let tag = bytes[*cursor];
        *cursor += 1;
        match tag {
            0x08 => break,
            0x00 => {
                let key = read_cstr(bytes, cursor)?;
                let map = read_map(bytes, cursor)?;
                entries.push((key, VdfVal::Map(map)));
            }
            0x01 => {
                let key = read_cstr(bytes, cursor)?;
                let val = read_cstr(bytes, cursor)?;
                entries.push((key, VdfVal::Str(val)));
            }
            0x02 => {
                let key = read_cstr(bytes, cursor)?;
                if *cursor + 4 > bytes.len() {
                    return Err("Unexpected EOF reading uint32 in shortcuts.vdf".into());
                }
                let n = u32::from_le_bytes([
                    bytes[*cursor],
                    bytes[*cursor + 1],
                    bytes[*cursor + 2],
                    bytes[*cursor + 3],
                ]);
                *cursor += 4;
                entries.push((key, VdfVal::U32(n)));
            }
            other => {
                return Err(format!("Unsupported shortcuts.vdf field tag 0x{other:02x}"));
            }
        }
    }
    Ok(entries)
}

fn write_cstr(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(s.as_bytes());
    out.push(0x00);
}

fn write_str(out: &mut Vec<u8>, key: &str, value: &str) {
    out.push(0x01);
    write_cstr(out, key);
    write_cstr(out, value);
}

fn write_u32(out: &mut Vec<u8>, key: &str, value: u32) {
    out.push(0x02);
    write_cstr(out, key);
    out.extend_from_slice(&value.to_le_bytes());
}

fn quote_steam_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".into();
    }
    if arg.bytes().all(|b| !b.is_ascii_whitespace() && b != b'"') {
        arg.to_owned()
    } else {
        format!("\"{}\"", arg.replace('"', "\\\""))
    }
}

pub fn shortcut_from_emulated_game(game: &LibraryGame) -> Option<SteamShortcut> {
    if game.store != "emulated" {
        return None;
    }
    let launch = game.launch.as_ref()?;
    let ActionTarget::Command { program, args, cwd, .. } = &launch.target else {
        return None;
    };
    let resolved_exe = if Path::new(program).is_absolute() {
        program.clone()
    } else {
        crate::discovery::program(program).unwrap_or_else(|| program.clone())
    };
    let start_dir = cwd
        .clone()
        .or_else(|| {
            Path::new(&resolved_exe)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let exe_quoted = format!("\"{resolved_exe}\"");
    let start_dir_quoted = format!("\"{start_dir}\"");
    let launch_options = args
        .iter()
        .map(|a| quote_steam_arg(a))
        .collect::<Vec<_>>()
        .join(" ");

    let mut tags = vec!["Raesir".to_owned(), "Emulated".to_owned()];
    if let Some(platform) = sideload::emulated_platform_hint(game)
        && !tags.iter().any(|t| t.eq_ignore_ascii_case(platform))
    {
        tags.push(platform.to_owned());
    }
    Some(SteamShortcut::new(
        game.title.clone(),
        exe_quoted,
        start_dir_quoted,
        launch_options,
        tags,
    ))
}

pub fn sync_emulated_to_steam(
    cache_dir: &Path,
    report: &Report,
) -> Result<SteamSyncReport, String> {
    let configs = steam::userdata::account_configs(report);
    if configs.is_empty() {
        return Err("No Steam user profile found to sync shortcuts".into());
    }
    let emulated_games: Vec<&LibraryGame> = report
        .catalog
        .iter()
        .filter(|g| g.store == "emulated")
        .collect();
    if emulated_games.is_empty() {
        return Err("No emulated games found yet. Add a ROM folder or import games first.".into());
    }

    let config_dirs: Vec<PathBuf> = configs.into_iter().map(|(_, dir)| dir).collect();
    sync_emulated_into_configs(&config_dirs, &emulated_games, cache_dir)
}

pub(crate) fn sync_emulated_into_configs(
    config_dirs: &[PathBuf],
    games: &[&LibraryGame],
    cache_dir: &Path,
) -> Result<SteamSyncReport, String> {
    let mut summary = SteamSyncReport::default();
    let mut desired: Vec<(&LibraryGame, SteamShortcut)> = Vec::new();
    for &game in games {
        if let Some(sc) = shortcut_from_emulated_game(game) {
            desired.push((game, sc));
        }
    }
    if desired.is_empty() {
        return Ok(summary);
    }

    for config_dir in config_dirs {
        fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
        let vdf_path = config_dir.join("shortcuts.vdf");
        let mut existing = if vdf_path.is_file() {
            let bytes = fs::read(&vdf_path).map_err(|e| e.to_string())?;
            let backup = config_dir.join("shortcuts.vdf.raesir.bak");
            if !backup.exists() {
                let _ = fs::write(&backup, &bytes);
            }
            parse_shortcuts_vdf(&bytes).unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut index_by_identity: BTreeMap<(String, String), usize> = existing
            .iter()
            .enumerate()
            .map(|(i, s)| ((s.app_name.to_lowercase(), s.exe.clone()), i))
            .collect();

        for (_, sc) in &desired {
            let key = (sc.app_name.to_lowercase(), sc.exe.clone());
            if let Some(&pos) = index_by_identity.get(&key) {
                let cur = &mut existing[pos];
                let changed = cur.start_dir != sc.start_dir
                    || cur.launch_options != sc.launch_options
                    || cur.tags != sc.tags;
                if changed {
                    cur.start_dir = sc.start_dir.clone();
                    cur.launch_options = sc.launch_options.clone();
                    cur.tags = sc.tags.clone();
                    summary.shortcuts_updated += 1;
                }
            } else {
                let pos = existing.len();
                existing.push(sc.clone());
                index_by_identity.insert(key, pos);
                summary.shortcuts_added += 1;
            }
        }

        let serialized = serialize_shortcuts_vdf(&existing);
        write_atomic(&vdf_path, &serialized)?;

        let grid_dir = config_dir.join("grid");
        fs::create_dir_all(&grid_dir).map_err(|e| e.to_string())?;
        for (game, sc) in &desired {
            let appid = sc.appid;
            let written = ensure_grid_artwork(&grid_dir, appid, game, cache_dir);
            summary.covers_written += written;
        }
        summary.accounts_synced += 1;
    }

    Ok(summary)
}

fn ensure_grid_artwork(
    grid_dir: &Path,
    appid: u32,
    game: &LibraryGame,
    cache_dir: &Path,
) -> usize {
    let mut written = 0usize;
    let portrait_exists = grid_exists(grid_dir, &format!("{appid}p"));
    let wide_exists = grid_exists(grid_dir, &format!("{appid}"));
    let hero_exists = grid_exists(grid_dir, &format!("{appid}_hero"));

    if portrait_exists && wide_exists && hero_exists {
        return 0;
    }

    let mut portrait_bytes: Option<(Vec<u8>, &'static str)> = None;

    if let Some(local_cover) = game.cover.as_deref().filter(|p| Path::new(p).is_file())
        && let Ok(bytes) = fs::read(local_cover)
    {
        portrait_bytes = Some((bytes, guess_image_ext(local_cover)));
    } else if let Some(cached) = artwork::cached(game, &cache_dir.join("artwork"))
        && let Ok(bytes) = fs::read(&cached.path)
    {
        let ext = detect_image_ext(&bytes);
        portrait_bytes = Some((bytes, ext));
    }

    if portrait_bytes.is_none() && !crate::http::network_disabled() {
        let cancel = AtomicBool::new(false);
        if let Ok(art) = artwork::fetch_cancelable(game, &cache_dir.join("artwork"), &cancel)
            && let Ok(bytes) = fs::read(&art.path)
        {
            let ext = detect_image_ext(&bytes);
            portrait_bytes = Some((bytes, ext));
        }
    }

    if let Some((bytes, ext)) = &portrait_bytes {
        if !portrait_exists
            && write_atomic(&grid_dir.join(format!("{appid}p.{ext}")), bytes).is_ok()
        {
            written += 1;
        }
        if !wide_exists && write_atomic(&grid_dir.join(format!("{appid}.{ext}")), bytes).is_ok() {
            written += 1;
        }
        if !hero_exists
            && write_atomic(&grid_dir.join(format!("{appid}_hero.{ext}")), bytes).is_ok()
        {
            written += 1;
        }
    }

    written
}

fn grid_exists(dir: &Path, stem: &str) -> bool {
    ["png", "jpg", "jpeg", "webp"]
        .iter()
        .any(|ext| dir.join(format!("{stem}.{ext}")).is_file())
}

fn guess_image_ext(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "png"
    } else if lower.ends_with(".webp") {
        "webp"
    } else {
        "jpg"
    }
}

fn detect_image_ext(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else {
        "jpg"
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid destination path")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_vdf_roundtrips_and_matches_steam_vdf_parser() {
        let sc = SteamShortcut::new(
            "Kirby and the Forgotten Land".into(),
            "\"/home/deck/Applications/Eden.AppImage\"".into(),
            "\"/home/deck/Applications\"".into(),
            "-f -g \"/home/deck/ROMs/kirby.nsp\"".into(),
            vec!["Raesir".into(), "Nintendo Switch".into()],
        );
        assert!(sc.appid >= 0x8000_0000);
        let bytes = serialize_shortcuts_vdf(&[sc.clone()]);
        let parsed = parse_shortcuts_vdf(&bytes).unwrap();
        assert_eq!(parsed, vec![sc.clone()]);
        assert!(steam_vdf_parser::parse_shortcuts(&bytes).is_ok());
    }

    #[test]
    fn sync_preserves_existing_user_shortcuts_and_exports_grid_artwork() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join("userdata/12345/config");
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&config_dir).unwrap();

        let existing = SteamShortcut::new(
            "My Custom Tool".into(),
            "\"/usr/bin/custom\"".into(),
            "\"/usr/bin\"".into(),
            "".into(),
            vec!["Tools".into()],
        );
        fs::write(
            config_dir.join("shortcuts.vdf"),
            serialize_shortcuts_vdf(&[existing.clone()]),
        )
        .unwrap();

        let cover_path = dir.path().join("botw.png");
        fs::write(&cover_path, b"\x89PNG\r\n\x1a\nfake").unwrap();

        let mut game = crate::catalog::entry(
            "emulated",
            "botw",
            "The Legend of Zelda: Breath of the Wild",
            vec![],
            "sideload",
        );
        game.cover = Some(cover_path.to_string_lossy().into_owned());
        game.launch = Some(crate::catalog::command(
            "Cemu",
            "/home/deck/Applications/Cemu.AppImage".into(),
            vec!["-f".into(), "-g".into(), "/home/deck/ROMs/botw.wua".into()],
        ));

        let report =
            sync_emulated_into_configs(&[config_dir.clone()], &[&game], &cache_dir).unwrap();
        assert_eq!(report.accounts_synced, 1);
        assert_eq!(report.shortcuts_added, 1);
        assert!(report.covers_written >= 1);

        let all = parse_shortcuts_vdf(&fs::read(config_dir.join("shortcuts.vdf")).unwrap()).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].app_name, "My Custom Tool");
        assert_eq!(all[1].app_name, "The Legend of Zelda: Breath of the Wild");
        assert!(!all[1].launch_options.contains("%command%"));
        assert!(all[1].launch_options.contains("-f -g"));
        assert!(config_dir.join(format!("grid/{}p.png", all[1].appid)).is_file());
        assert!(config_dir.join("shortcuts.vdf.raesir.bak").is_file());

        // Second sync is idempotent
        let second = sync_emulated_into_configs(&[config_dir], &[&game], &cache_dir).unwrap();
        assert_eq!(second.shortcuts_added, 0);
        assert_eq!(second.shortcuts_updated, 0);
    }
}
