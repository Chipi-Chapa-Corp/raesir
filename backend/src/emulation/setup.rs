use super::{
    catalog::{LaunchKind, definition, definition_profile},
    detect::{SystemEnv, detect_emulators_with_data},
};
use crate::{model::Os, platform, sideload};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmulatorSetupStatus {
    pub definition_id: String,
    pub is_steam_deck: bool,
    pub keys_installed: Option<bool>,
    pub firmware_installed: Option<bool>,
    pub audio_ready: Option<bool>,
    pub controller_ready: Option<bool>,
    pub rom_count: usize,
    pub rom_dirs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchKeysReport {
    pub files_installed: Vec<String>,
    pub target_dirs: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportGamesReport {
    pub roms_added: usize,
    pub folders_registered: usize,
    pub wiiu_content_installed: usize,
    pub notes: Vec<String>,
}

pub fn is_steam_deck() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    if std::env::var("SteamDeck").as_deref() == Ok("1")
        || std::env::var("SteamGamepadUI").as_deref() == Ok("1")
        || std::env::var_os("GAMESCOPE_WAYLAND_DISPLAY").is_some()
    {
        return true;
    }
    if let Ok(product) = fs::read_to_string("/sys/devices/virtual/dmi/id/product_name") {
        let trimmed = product.trim();
        if trimmed.eq_ignore_ascii_case("Jupiter") || trimmed.eq_ignore_ascii_case("Galileo") {
            return true;
        }
    }
    if let Ok(os_release) = fs::read_to_string("/etc/os-release")
        && os_release.lines().any(|l| l.trim() == "ID=steamos")
    {
        return true;
    }
    false
}

fn xdg_config_dir(home: &Path) -> PathBuf {
    let is_host_home = platform::home().as_deref() == Some(home);
    if cfg!(windows) {
        is_host_home
            .then(|| std::env::var_os("APPDATA").map(PathBuf::from))
            .flatten()
            .unwrap_or_else(|| home.join("AppData/Roaming"))
    } else if is_host_home {
        crate::ferestre::host_dir(home, "XDG_CONFIG_HOME", ".config")
    } else {
        home.join(".config")
    }
}

fn xdg_data_dir(home: &Path) -> PathBuf {
    let is_host_home = platform::home().as_deref() == Some(home);
    if cfg!(windows) {
        is_host_home
            .then(|| std::env::var_os("APPDATA").map(PathBuf::from))
            .flatten()
            .unwrap_or_else(|| home.join("AppData/Roaming"))
    } else if is_host_home {
        crate::ferestre::host_dir(home, "XDG_DATA_HOME", ".local/share")
    } else {
        home.join(".local/share")
    }
}

pub fn switch_keys_dirs(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let config = xdg_config_dir(home);
    let data = xdg_data_dir(home);
    if cfg!(windows) {
        vec![
            ("eden", data.join("eden/keys")),
            ("ryubing", data.join("Ryujinx/system")),
            ("kenji_nx", data.join("KenjiNX/system")),
        ]
    } else {
        vec![
            ("eden", data.join("eden/keys")),
            ("ryubing", config.join("Ryujinx/system")),
            ("kenji_nx", config.join("KenjiNX/system")),
        ]
    }
}

pub fn switch_firmware_dirs(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let config = xdg_config_dir(home);
    let data = xdg_data_dir(home);
    if cfg!(windows) {
        vec![
            ("eden", data.join("eden/nand/system/Contents/registered")),
            ("ryubing", data.join("Ryujinx/bis/system/Contents/registered")),
        ]
    } else {
        vec![
            ("eden", data.join("eden/nand/system/Contents/registered")),
            ("ryubing", config.join("Ryujinx/bis/system/Contents/registered")),
        ]
    }
}

pub fn cemu_config_dir(home: &Path) -> PathBuf {
    let flatpak = home.join(".var/app/info.cemu.Cemu/config/Cemu");
    let native = xdg_config_dir(home).join("Cemu");
    if !native.join("settings.xml").is_file() && flatpak.join("settings.xml").is_file() {
        flatpak
    } else {
        native
    }
}

pub fn cemu_data_dir(home: &Path) -> PathBuf {
    let flatpak = home.join(".var/app/info.cemu.Cemu/data/Cemu");
    let native = xdg_data_dir(home).join("Cemu");
    if !native.join("mlc01").is_dir() && flatpak.join("mlc01").is_dir() {
        flatpak
    } else {
        native
    }
}

pub fn eden_config_dir(home: &Path) -> PathBuf {
    for candidate in eden_config_candidates(home, None) {
        if candidate.join("qt-config.ini").is_file() {
            return candidate;
        }
    }
    xdg_config_dir(home).join("eden")
}

fn detected_exe_dir(detected: &[super::detect::DetectedEmulator], def_id: &str) -> Option<PathBuf> {
    let emu = detected.iter().find(|d| d.definition_id == def_id)?;
    if emu.launch_kind != LaunchKind::Native {
        return None;
    }
    let exe = Path::new(&emu.executable);
    exe.parent().filter(|p| p.is_dir()).map(Path::to_path_buf)
}

fn cemu_config_candidates(home: &Path, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        xdg_config_dir(home).join("Cemu"),
        home.join(".var/app/info.cemu.Cemu/config/Cemu"),
    ];
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("portable"));
        dirs.push(dir.to_path_buf());
    }
    dirs
}

fn cemu_data_candidates(home: &Path, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        xdg_data_dir(home).join("Cemu"),
        home.join(".var/app/info.cemu.Cemu/data/Cemu"),
    ];
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("portable"));
        dirs.push(dir.to_path_buf());
    }
    dirs
}

fn eden_config_candidates(home: &Path, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        xdg_config_dir(home).join("eden"),
        home.join(".var/app/dev.eden_emu.eden/config/eden"),
        home.join(".var/app/dev.eden_emu.eden/config/eden/config"),
        home.join(".var/app/org.eden_emu.eden/config/eden"),
        home.join(".var/app/org.eden_emu.eden/config/eden/config"),
    ];
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("user/config"));
    }
    dirs
}

fn eden_keys_candidates(home: &Path, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        xdg_data_dir(home).join("eden/keys"),
        home.join(".var/app/dev.eden_emu.eden/data/eden/keys"),
        home.join(".var/app/org.eden_emu.eden/data/eden/keys"),
    ];
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("user/keys"));
    }
    dirs
}

fn eden_firmware_candidates(home: &Path, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        xdg_data_dir(home).join("eden/nand/system/Contents/registered"),
        home.join(".var/app/dev.eden_emu.eden/data/eden/nand/system/Contents/registered"),
        home.join(".var/app/org.eden_emu.eden/data/eden/nand/system/Contents/registered"),
    ];
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("user/nand/system/Contents/registered"));
    }
    for cfg_dir in eden_config_candidates(home, exe_dir) {
        if let Ok(ini) = fs::read_to_string(cfg_dir.join("qt-config.ini"))
            && let Some(nand) = parse_eden_nand_dir(&ini, home)
        {
            dirs.push(nand.join("system/Contents/registered"));
        }
    }
    dirs
}

fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

fn parse_eden_nand_dir(ini: &str, home: &Path) -> Option<PathBuf> {
    let mut in_storage = false;
    for raw in ini.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_storage = line.eq_ignore_ascii_case("[Data Storage]");
            continue;
        }
        if !in_storage {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("nand_directory") {
            let trimmed = val.trim().trim_matches('"');
            if !trimmed.is_empty() {
                return Some(expand_tilde(trimmed, home));
            }
        }
    }
    None
}

fn dir_has_prod_keys(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case("prod.keys"))
            && entry.path().is_file()
    })
}

fn eden_ini_has_controller(ini: &str) -> bool {
    let mut connected_disabled = false;
    let mut has_binding = false;
    for raw in ini.lines() {
        let line = raw.trim();
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim().trim_matches('"');
        if key == "player_0_connected" && val.eq_ignore_ascii_case("false") {
            connected_disabled = true;
        }
        if matches!(key, "player_0_lstick" | "player_0_button_a")
            && !val.is_empty()
            && !val.eq_ignore_ascii_case("[empty]")
        {
            has_binding = true;
        }
    }
    !connected_disabled && has_binding
}

fn cemu_dir_has_controller(cfg_dir: &Path) -> bool {
    let profiles = cfg_dir.join("controllerProfiles");
    let Ok(entries) = fs::read_dir(&profiles) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
            && fs::read_to_string(&path)
                .ok()
                .is_some_and(|xml| xml.contains("<controller>") && xml.contains("<mappings>"))
    })
}

fn cemu_settings_audio_ready(xml: &str) -> bool {
    let empty_device = xml.contains("<TVDevice></TVDevice>") || xml.contains("<TVDevice/>");
    if empty_device {
        return false;
    }
    xml.contains("<TVDevice>") || xml.contains("<api>1</api>") || xml.contains("<api>2</api>")
}

pub(crate) fn parse_cemu_settings_paths(xml: &str) -> (Vec<PathBuf>, Option<PathBuf>) {
    let mut game_paths = Vec::new();
    let mut mlc_path = None;
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return (game_paths, mlc_path);
    };
    for node in doc.descendants() {
        if node.has_tag_name("GamePaths") {
            for entry in node.children().filter(|c| c.has_tag_name("Entry")) {
                if let Some(text) = entry.text().map(str::trim).filter(|s| !s.is_empty()) {
                    game_paths.push(PathBuf::from(text));
                }
            }
        } else if node.has_tag_name("mlc_path")
            && let Some(text) = node.text().map(str::trim).filter(|s| !s.is_empty())
        {
            mlc_path = Some(PathBuf::from(text));
        }
    }
    (game_paths, mlc_path)
}

pub(crate) fn parse_eden_game_dirs(ini: &str, home: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut in_ui = false;
    for raw in ini.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_ui = line.eq_ignore_ascii_case("[UI]");
            continue;
        }
        if !in_ui {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let norm_key = key.trim().replace("%5C", "\\").replace("%5c", "\\").replace('/', "\\");
        if norm_key.starts_with("Paths\\gamedirs\\") && norm_key.ends_with("\\path") {
            let trimmed = val.trim().trim_matches('"');
            if trimmed.is_empty()
                || matches!(trimmed, "SDMC" | "NAND" | "USER" | "sdmc" | "nand" | "user")
            {
                continue;
            }
            dirs.push(expand_tilde(trimmed, home));
        }
    }
    dirs
}

fn emudeck_rom_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = vec![home.join("Emulation/roms")];
    if cfg!(target_os = "linux") {
        let media = Path::new("/run/media");
        if let Ok(entries) = fs::read_dir(media) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let direct = p.join("Emulation/roms");
                if direct.is_dir() {
                    roots.push(direct);
                }
                if let Ok(sub) = fs::read_dir(&p) {
                    for child in sub.flatten() {
                        let nested = child.path().join("Emulation/roms");
                        if nested.is_dir() {
                            roots.push(nested);
                        }
                    }
                }
            }
        }
    }
    roots
}

pub fn auto_discovered_rom_folders(data_dir: &Path) -> Vec<sideload::RomFolder> {
    let Some(home) = platform::home() else {
        return Vec::new();
    };
    let detected = detect_emulators_with_data(&SystemEnv, Some(data_dir));
    auto_discovered_rom_folders_in(&home, &detected)
}

pub(crate) fn auto_discovered_rom_folders_in(
    home: &Path,
    detected: &[super::detect::DetectedEmulator],
) -> Vec<sideload::RomFolder> {
    let mut out = Vec::new();
    let mut seen: std::collections::HashSet<(String, PathBuf)> = std::collections::HashSet::new();
    let emudeck_roots = emudeck_rom_roots(home);

    let mut push_dir = |emu: &super::detect::DetectedEmulator, dir: PathBuf| {
        if !dir.is_dir() {
            return;
        }
        let canon = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen.insert((emu.definition_id.clone(), canon)) {
            return;
        }
        let Some(def) = definition(&emu.definition_id) else {
            return;
        };
        let Some(profile) = definition_profile(&emu.definition_id, "") else {
            return;
        };
        out.push(sideload::RomFolder {
            id: format!("auto:{}:{}", emu.definition_id, dir.to_string_lossy()),
            name: format!("{} ({})", profile.platform_name, def.name),
            emulator_id: emu.definition_id.clone(),
            profile_id: profile.id.to_owned(),
            emulator_name: def.name.to_owned(),
            platform_name: profile.platform_name.to_owned(),
            launch_kind: emu.launch_kind,
            executable: emu.executable.clone(),
            flatpak_id: emu.flatpak_id.clone(),
            args_template: profile.arguments.to_owned(),
            directory: dir.to_string_lossy().into_owned(),
            extensions: profile.extensions.iter().map(|s| (*s).to_owned()).collect(),
            rom_glob: None,
            scan_subfolders: true,
            os: Os::host(),
        });
    };

    for emu in detected {
        let exe_dir = (emu.launch_kind == LaunchKind::Native)
            .then(|| Path::new(&emu.executable).parent().filter(|p| p.is_dir()))
            .flatten();
        match emu.definition_id.as_str() {
            "cemu" => {
                let mut mlc_dirs: Vec<PathBuf> = cemu_data_candidates(home, exe_dir)
                    .into_iter()
                    .map(|d| d.join("mlc01"))
                    .collect();
                for cfg_dir in cemu_config_candidates(home, exe_dir) {
                    if let Ok(xml) = fs::read_to_string(cfg_dir.join("settings.xml")) {
                        let (paths, custom_mlc) = parse_cemu_settings_paths(&xml);
                        for p in paths {
                            push_dir(emu, p);
                        }
                        if let Some(mlc) = custom_mlc {
                            mlc_dirs.push(mlc);
                        }
                    }
                }
                for mlc in mlc_dirs {
                    let base_titles = mlc.join("usr/title/00050000");
                    push_dir(emu, base_titles);
                }
                for root in &emudeck_roots {
                    push_dir(emu, root.join("wiiu/roms"));
                    push_dir(emu, root.join("wiiu"));
                }
            }
            "eden" | "ryubing" | "kenji_nx" => {
                if emu.definition_id == "eden" {
                    for cfg_dir in eden_config_candidates(home, exe_dir) {
                        if let Ok(ini) = fs::read_to_string(cfg_dir.join("qt-config.ini")) {
                            for p in parse_eden_game_dirs(&ini, home) {
                                push_dir(emu, p);
                            }
                        }
                    }
                }
                for root in &emudeck_roots {
                    push_dir(emu, root.join("switch"));
                }
            }
            _ => {}
        }
    }
    out
}

fn is_switch_emulator(def_id: &str) -> bool {
    matches!(def_id, "eden" | "ryubing" | "kenji_nx")
}

fn dir_has_nca_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        name.ends_with(".nca")
    })
}

pub fn inspect_setup(data_dir: &Path, def_id: &str) -> EmulatorSetupStatus {
    let home = platform::home();
    inspect_setup_in(data_dir, home.as_deref(), def_id, is_steam_deck())
}

pub(crate) fn inspect_setup_in(
    data_dir: &Path,
    home: Option<&Path>,
    def_id: &str,
    deck: bool,
) -> EmulatorSetupStatus {
    let store = sideload::load(data_dir);
    let mut folders: Vec<sideload::RomFolder> = store
        .rom_folders
        .iter()
        .filter(|f| f.emulator_id == def_id)
        .cloned()
        .collect();
    let detected = if home.is_some() {
        detect_emulators_with_data(&SystemEnv, Some(data_dir))
    } else {
        Vec::new()
    };
    if let Some(home) = home {
        for auto in auto_discovered_rom_folders_in(home, &detected) {
            if auto.emulator_id == def_id
                && !folders.iter().any(|existing| existing.directory == auto.directory)
            {
                folders.push(auto);
            }
        }
    }
    let rom_dirs: Vec<String> = folders.iter().map(|f| f.directory.clone()).collect();
    let rom_count = folders
        .iter()
        .map(|f| {
            super::scan::scan_directory(
                Path::new(&f.directory),
                &f.extensions,
                f.rom_glob.as_deref(),
                f.scan_subfolders,
            )
            .len()
        })
        .sum();

    let mut status = EmulatorSetupStatus {
        definition_id: def_id.to_owned(),
        is_steam_deck: deck,
        keys_installed: None,
        firmware_installed: None,
        audio_ready: None,
        controller_ready: None,
        rom_count,
        rom_dirs,
    };

    let Some(home) = home else {
        return status;
    };

    let exe_dir = detected_exe_dir(&detected, def_id);

    if is_switch_emulator(def_id) {
        if def_id == "eden" {
            status.keys_installed = Some(
                eden_keys_candidates(home, exe_dir.as_deref())
                    .into_iter()
                    .any(|dir| dir_has_prod_keys(&dir)),
            );
            status.firmware_installed = Some(
                eden_firmware_candidates(home, exe_dir.as_deref())
                    .into_iter()
                    .any(|dir| dir_has_nca_files(&dir)),
            );
        } else {
            let key_dir = switch_keys_dirs(home)
                .into_iter()
                .find(|(id, _)| *id == def_id)
                .map(|(_, p)| p);
            status.keys_installed = Some(
                key_dir.is_some_and(|dir| dir_has_prod_keys(&dir)),
            );
            let fw_dir = switch_firmware_dirs(home)
                .into_iter()
                .find(|(id, _)| *id == def_id)
                .map(|(_, p)| p);
            status.firmware_installed = Some(fw_dir.is_some_and(|dir| dir_has_nca_files(&dir)));
        }
        if def_id == "eden" {
            let ready = eden_config_candidates(home, exe_dir.as_deref())
                .into_iter()
                .any(|dir| {
                    fs::read_to_string(dir.join("qt-config.ini"))
                        .ok()
                        .is_some_and(|text| eden_ini_has_controller(&text))
                });
            status.controller_ready = Some(ready);
        }
    } else if def_id == "cemu" {
        let cfg_dirs = cemu_config_candidates(home, exe_dir.as_deref());
        let audio_ok = cfg_dirs.iter().any(|cfg| {
            fs::read_to_string(cfg.join("settings.xml"))
                .ok()
                .is_some_and(|xml| cemu_settings_audio_ready(&xml))
        });
        status.audio_ready = Some(audio_ok);
        let ctrl_ok = cfg_dirs.iter().any(|cfg| cemu_dir_has_controller(cfg));
        status.controller_ready = Some(ctrl_ok);
    }

    status
}

pub fn auto_configure_emulator(def_id: &str) -> Result<Vec<String>, String> {
    let deck = is_steam_deck();
    configure_emulator(def_id, deck, true)
}

pub fn configure_emulator(
    def_id: &str,
    deck_mode: bool,
    physical_abxy: bool,
) -> Result<Vec<String>, String> {
    let home = platform::home().ok_or("Could not determine home directory")?;
    configure_emulator_in(&home, def_id, deck_mode, physical_abxy)
}

pub(crate) fn configure_emulator_in(
    home: &Path,
    def_id: &str,
    deck_mode: bool,
    physical_abxy: bool,
) -> Result<Vec<String>, String> {
    let controller = active_sdl_controller();
    configure_emulator_with_controller(home, def_id, deck_mode, physical_abxy, &controller)
}

fn configure_emulator_with_controller(
    home: &Path,
    def_id: &str,
    deck_mode: bool,
    physical_abxy: bool,
    controller: &SdlController,
) -> Result<Vec<String>, String> {
    let mut applied = Vec::new();
    match def_id {
        "cemu" => {
            let cfg_dir = cemu_config_dir(home);
            fs::create_dir_all(&cfg_dir).map_err(|e| e.to_string())?;
            let settings_path = cfg_dir.join("settings.xml");
            let existing = fs::read_to_string(&settings_path).ok();
            let patched = patch_cemu_settings_xml(existing.as_deref());
            write_atomic(&settings_path, patched.as_bytes())?;
            applied.push("Cemu audio (Cubeb / default) & Vulkan async shaders configured".into());

            if deck_mode {
                let profiles_dir = cfg_dir.join("controllerProfiles");
                fs::create_dir_all(&profiles_dir).map_err(|e| e.to_string())?;
                let ctrl_path = profiles_dir.join("controller0.xml");
                let xml = cemu_steam_deck_controller_xml_for(physical_abxy, controller);
                write_atomic(&ctrl_path, xml.as_bytes())?;
                applied.push(format!(
                    "Cemu Steam Deck controller profile configured ({})",
                    controller.display_name
                ));
            }
        }
        "eden" => {
            let cfg_dir = eden_config_dir(home);
            fs::create_dir_all(&cfg_dir).map_err(|e| e.to_string())?;
            let ini_path = cfg_dir.join("qt-config.ini");
            let existing = fs::read_to_string(&ini_path).ok();
            let patched =
                patch_eden_qt_config_for(existing.as_deref(), deck_mode, physical_abxy, controller);
            write_atomic(&ini_path, patched.as_bytes())?;
            if deck_mode {
                applied.push(format!(
                    "Eden Vulkan, Handheld mode & controller configured ({})",
                    controller.display_name
                ));
            } else {
                applied.push("Eden Vulkan & async shader defaults configured".into());
            }
        }
        _ => {}
    }
    Ok(applied)
}

fn patch_cemu_settings_xml(existing: Option<&str>) -> String {
    let mut xml = match existing {
        Some(text) if text.contains("<content") => text.to_owned(),
        _ => "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<content>\n</content>\n".to_owned(),
    };

    let audio_block = concat!(
        "    <Audio>\n",
        "        <api>1</api>\n",
        "        <delay>2</delay>\n",
        "        <TVChannels>1</TVChannels>\n",
        "        <PadChannels>1</PadChannels>\n",
        "        <InputChannels>0</InputChannels>\n",
        "        <TVVolume>100</TVVolume>\n",
        "        <PadVolume>0</PadVolume>\n",
        "        <InputVolume>50</InputVolume>\n",
        "        <TVDevice>default</TVDevice>\n",
        "        <PadDevice></PadDevice>\n",
        "        <InputDevice></InputDevice>\n",
        "    </Audio>",
    );

    xml = upsert_xml_section(&xml, "Audio", audio_block, |section| {
        let mut s = section.to_owned();
        s = upsert_xml_tag(&s, "api", "1");
        s = upsert_xml_tag(&s, "TVChannels", "1");
        s = upsert_xml_tag(&s, "TVVolume", "100");
        if s.contains("<TVDevice></TVDevice>")
            || s.contains("<TVDevice/>")
            || !s.contains("<TVDevice>")
        {
            s = upsert_xml_tag(&s, "TVDevice", "default");
        }
        s
    });

    let graphic_block = concat!(
        "    <Graphic>\n",
        "        <api>1</api>\n",
        "        <AsyncCompile>true</AsyncCompile>\n",
        "    </Graphic>",
    );
    xml = upsert_xml_section(&xml, "Graphic", graphic_block, |section| {
        let mut s = section.to_owned();
        s = upsert_xml_tag(&s, "api", "1");
        s = upsert_xml_tag(&s, "AsyncCompile", "true");
        s
    });

    xml
}

fn upsert_xml_section(
    xml: &str,
    tag: &str,
    default_block: &str,
    patch: impl FnOnce(&str) -> String,
) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if let Some(start) = xml.find(&open)
        && let Some(rel_end) = xml[start..].find(&close)
    {
        let end = start + rel_end + close.len();
        let replaced = patch(&xml[start..end]);
        let mut out = String::with_capacity(xml.len() + 64);
        out.push_str(&xml[..start]);
        out.push_str(&replaced);
        out.push_str(&xml[end..]);
        return out;
    }
    if let Some(end) = xml.rfind("</content>") {
        let mut out = String::with_capacity(xml.len() + default_block.len() + 2);
        out.push_str(&xml[..end]);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(default_block);
        out.push('\n');
        out.push_str(&xml[end..]);
        return out;
    }
    xml.to_owned()
}

fn upsert_xml_tag(section: &str, tag: &str, value: &str) -> String {
    let self_closing = format!("<{tag}/>");
    let replacement = format!("<{tag}>{value}</{tag}>");
    if section.contains(&self_closing) {
        return section.replacen(&self_closing, &replacement, 1);
    }
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if let Some(start) = section.find(&open)
        && let Some(rel_end) = section[start..].find(&close)
    {
        let end = start + rel_end + close.len();
        let mut out = String::with_capacity(section.len() + value.len());
        out.push_str(&section[..start]);
        out.push_str(&replacement);
        out.push_str(&section[end..]);
        return out;
    }
    if let Some(last_close) = section.rfind("</") {
        let mut out = String::with_capacity(section.len() + replacement.len() + 12);
        out.push_str(&section[..last_close]);
        out.push_str("        ");
        out.push_str(&replacement);
        out.push('\n');
        out.push_str("    ");
        out.push_str(&section[last_close..]);
        return out;
    }
    section.to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdlController {
    pub guid: String,
    pub display_name: String,
}

impl SdlController {
    pub fn steam_virtual_gamepad() -> Self {
        Self {
            guid: "030079f6de280000ff11000001000000".into(),
            display_name: "Steam Virtual Gamepad".into(),
        }
    }
}

fn sdl_crc16(bytes: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in bytes {
        crc ^= u16::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

pub fn sdl_joystick_guid(
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: &str,
) -> String {
    let crc = if name.is_empty() {
        0
    } else {
        sdl_crc16(name.as_bytes())
    };
    let mut bytes = [0u8; 16];
    bytes[0..2].copy_from_slice(&bustype.to_le_bytes());
    bytes[2..4].copy_from_slice(&crc.to_le_bytes());
    bytes[4..6].copy_from_slice(&vendor.to_le_bytes());
    bytes[8..10].copy_from_slice(&product.to_le_bytes());
    bytes[12..14].copy_from_slice(&version.to_le_bytes());
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn sysfs_key_has_btn_south(cap_hex: &str) -> bool {
    const BTN_SOUTH_BIT: usize = 0x130;
    let words: Vec<u64> = cap_hex
        .split_whitespace()
        .filter_map(|w| u64::from_str_radix(w, 16).ok())
        .collect();
    let word_bits = usize::BITS as usize;
    let idx_from_right = BTN_SOUTH_BIT / word_bits;
    let bit = BTN_SOUTH_BIT % word_bits;
    if idx_from_right >= words.len() {
        return false;
    }
    let word = words[words.len() - 1 - idx_from_right];
    (word & (1u64 << bit)) != 0
}

pub fn detect_active_sdl_controller(sys_input: &Path) -> Option<SdlController> {
    let entries = fs::read_dir(sys_input).ok()?;
    let mut candidates: Vec<(u8, String, SdlController)> = Vec::new();
    for entry in entries.flatten() {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        if !entry_name.starts_with("event") {
            continue;
        }
        let dev = entry.path().join("device");
        let cap_key = fs::read_to_string(dev.join("capabilities/key")).unwrap_or_default();
        if !sysfs_key_has_btn_south(&cap_key) {
            continue;
        }
        let read_hex = |file: &str| {
            fs::read_to_string(dev.join("id").join(file))
                .ok()
                .and_then(|s| u16::from_str_radix(s.trim(), 16).ok())
        };
        let (Some(bustype), Some(vendor), Some(product), Some(version)) = (
            read_hex("bustype"),
            read_hex("vendor"),
            read_hex("product"),
            read_hex("version"),
        ) else {
            continue;
        };
        let raw_name = fs::read_to_string(dev.join("name"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let guid = sdl_joystick_guid(bustype, vendor, product, version, &raw_name);
        let (priority, display_name) = if vendor == 0x28de && product == 0x11ff {
            (0u8, "Steam Virtual Gamepad".to_owned())
        } else if vendor == 0x28de && product == 0x1205 {
            (
                1u8,
                if raw_name.is_empty() {
                    "Steam Deck".to_owned()
                } else {
                    raw_name
                },
            )
        } else {
            (
                2u8,
                if raw_name.is_empty() {
                    "Gamepad".to_owned()
                } else {
                    raw_name
                },
            )
        };
        candidates.push((
            priority,
            entry_name,
            SdlController { guid, display_name },
        ));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().next().map(|(_, _, ctrl)| ctrl)
}

fn active_sdl_controller() -> SdlController {
    #[cfg(target_os = "linux")]
    {
        if let Some(ctrl) = detect_active_sdl_controller(Path::new("/sys/class/input")) {
            return ctrl;
        }
    }
    SdlController::steam_virtual_gamepad()
}

pub fn sync_controller_for_launch(client: &str) {
    #[cfg(target_os = "linux")]
    {
        let Some(home) = platform::home() else {
            return;
        };
        let Some(controller) = detect_active_sdl_controller(Path::new("/sys/class/input")) else {
            return;
        };
        let _ = sync_controller_for_launch_in(&home, client, &controller);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = client;
    }
}

pub(crate) fn sync_controller_for_launch_in(
    home: &Path,
    client: &str,
    controller: &SdlController,
) -> Result<bool, String> {
    let lower = client.to_ascii_lowercase();
    if lower.contains("cemu") {
        let ctrl_path = cemu_config_dir(home).join("controllerProfiles/controller0.xml");
        let Ok(xml) = fs::read_to_string(&ctrl_path) else {
            return Ok(false);
        };
        if !xml.contains("<profile>SteamDeck</profile>") {
            return Ok(false);
        }
        let target_uuid = format!("0_{}", controller.guid);
        let updated = upsert_xml_tag(&xml, "uuid", &target_uuid);
        let updated = upsert_xml_tag(&updated, "display_name", &controller.display_name);
        if updated != xml {
            write_atomic(&ctrl_path, updated.as_bytes())?;
            return Ok(true);
        }
    } else if lower.contains("eden") {
        let ini_path = eden_config_dir(home).join("qt-config.ini");
        let Ok(text) = fs::read_to_string(&ini_path) else {
            return Ok(false);
        };
        let updated = replace_eden_sdl_guid(&text, &controller.guid);
        if updated != text {
            write_atomic(&ini_path, updated.as_bytes())?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn replace_eden_sdl_guid(ini: &str, new_guid: &str) -> String {
    let mut out = String::with_capacity(ini.len());
    for line in ini.split_inclusive('\n') {
        if line.contains("engine:sdl")
            && let Some(start) = line.find("guid:")
        {
            let rest = &line[start + 5..];
            let end_rel = rest
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            if end_rel == 32 {
                out.push_str(&line[..start + 5]);
                out.push_str(new_guid);
                out.push_str(&rest[end_rel..]);
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// Cemu's `EmulatedController::load` overwrites `m_mappings` with the last
/// `<controller>` block, so emitting strictly one Steam Virtual Gamepad block
/// guarantees Gaming Mode input works reliably on Steam Deck.
pub fn cemu_steam_deck_controller_xml(physical_abxy: bool) -> String {
    cemu_steam_deck_controller_xml_for(physical_abxy, &SdlController::steam_virtual_gamepad())
}

pub fn cemu_steam_deck_controller_xml_for(
    physical_abxy: bool,
    controller: &SdlController,
) -> String {
    let (btn_a, btn_b, btn_x, btn_y) = if physical_abxy {
        (0, 1, 2, 3)
    } else {
        (1, 0, 3, 2)
    };
    let guid = &controller.guid;
    let display_name = &controller.display_name;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<emulated_controller>
    <type>Wii U GamePad</type>
    <profile>SteamDeck</profile>
    <controller>
        <api>SDLController</api>
        <uuid>0_{guid}</uuid>
        <display_name>{display_name}</display_name>
        <rumble>0</rumble>
        <axis>
            <deadzone>0.25</deadzone>
            <range>1</range>
        </axis>
        <rotation>
            <deadzone>0.25</deadzone>
            <range>1</range>
        </rotation>
        <trigger>
            <deadzone>0.25</deadzone>
            <range>1</range>
        </trigger>
        <mappings>
            <entry><mapping>1</mapping><button>{btn_a}</button></entry>
            <entry><mapping>2</mapping><button>{btn_b}</button></entry>
            <entry><mapping>3</mapping><button>{btn_x}</button></entry>
            <entry><mapping>4</mapping><button>{btn_y}</button></entry>
            <entry><mapping>5</mapping><button>9</button></entry>
            <entry><mapping>6</mapping><button>10</button></entry>
            <entry><mapping>7</mapping><button>42</button></entry>
            <entry><mapping>8</mapping><button>43</button></entry>
            <entry><mapping>9</mapping><button>6</button></entry>
            <entry><mapping>10</mapping><button>4</button></entry>
            <entry><mapping>11</mapping><button>11</button></entry>
            <entry><mapping>12</mapping><button>12</button></entry>
            <entry><mapping>13</mapping><button>13</button></entry>
            <entry><mapping>14</mapping><button>14</button></entry>
            <entry><mapping>15</mapping><button>7</button></entry>
            <entry><mapping>16</mapping><button>8</button></entry>
            <entry><mapping>17</mapping><button>45</button></entry>
            <entry><mapping>18</mapping><button>39</button></entry>
            <entry><mapping>19</mapping><button>44</button></entry>
            <entry><mapping>20</mapping><button>38</button></entry>
            <entry><mapping>21</mapping><button>47</button></entry>
            <entry><mapping>22</mapping><button>41</button></entry>
            <entry><mapping>23</mapping><button>46</button></entry>
            <entry><mapping>24</mapping><button>40</button></entry>
        </mappings>
    </controller>
</emulated_controller>
"#
    )
}

#[cfg(test)]
fn patch_eden_qt_config(existing: Option<&str>, deck_mode: bool) -> String {
    patch_eden_qt_config_for(
        existing,
        deck_mode,
        true,
        &SdlController::steam_virtual_gamepad(),
    )
}

fn patch_eden_qt_config_for(
    existing: Option<&str>,
    deck_mode: bool,
    physical_abxy: bool,
    controller: &SdlController,
) -> String {
    let mut lines: Vec<String> = existing
        .unwrap_or("")
        .lines()
        .map(str::to_owned)
        .collect();

    let mut renderer_kv: Vec<(&str, String)> = vec![
        ("backend\\default", "false".into()),
        ("backend", "1".into()),
        ("use_asynchronous_shaders\\default", "false".into()),
        ("use_asynchronous_shaders", "true".into()),
    ];
    let mut system_kv: Vec<(&str, String)> = Vec::new();
    let mut controls_kv: Vec<(&str, String)> = vec![
        ("player_0_connected\\default", "false".into()),
        ("player_0_connected", "true".into()),
        ("player_0_type\\default", "false".into()),
        ("player_0_type", "0".into()),
    ];
    if deck_mode {
        system_kv.push(("use_docked_mode\\default", "false".into()));
        system_kv.push(("use_docked_mode", "false".into()));
        renderer_kv.push(("resolution_setup\\default", "false".into()));
        renderer_kv.push(("resolution_setup", "2".into()));

        let guid = &controller.guid;
        let (btn_a, btn_b, btn_x, btn_y) = if physical_abxy {
            (0, 1, 2, 3)
        } else {
            (1, 0, 3, 2)
        };
        let sdl_btn = |b: u8| format!("\"button:{b},engine:sdl,guid:{guid},port:0\"");
        let sdl_hat =
            |dir: &str| format!("\"direction:{dir},engine:sdl,guid:{guid},hat:0,port:0\"");
        let sdl_trigger = |axis: u8| {
            format!("\"axis:{axis},direction:+,engine:sdl,guid:{guid},port:0,threshold:0.500000\"")
        };
        let sdl_stick = |ax: u8, ay: u8| {
            format!(
                "\"axis_x:{ax},axis_y:{ay},deadzone:0.150000,engine:sdl,guid:{guid},invert_x:+,invert_y:+,offset_x:0.000000,offset_y:0.000000,port:0,range:0.950000,threshold:0.500000\""
            )
        };

        let bindings: [(&str, &str, String); 18] = [
            ("player_0_button_a\\default", "player_0_button_a", sdl_btn(btn_a)),
            ("player_0_button_b\\default", "player_0_button_b", sdl_btn(btn_b)),
            ("player_0_button_x\\default", "player_0_button_x", sdl_btn(btn_x)),
            ("player_0_button_y\\default", "player_0_button_y", sdl_btn(btn_y)),
            ("player_0_button_l\\default", "player_0_button_l", sdl_btn(4)),
            ("player_0_button_r\\default", "player_0_button_r", sdl_btn(5)),
            ("player_0_button_zl\\default", "player_0_button_zl", sdl_trigger(2)),
            ("player_0_button_zr\\default", "player_0_button_zr", sdl_trigger(5)),
            ("player_0_button_minus\\default", "player_0_button_minus", sdl_btn(6)),
            ("player_0_button_plus\\default", "player_0_button_plus", sdl_btn(7)),
            ("player_0_button_home\\default", "player_0_button_home", sdl_btn(8)),
            ("player_0_button_lstick\\default", "player_0_button_lstick", sdl_btn(9)),
            ("player_0_button_rstick\\default", "player_0_button_rstick", sdl_btn(10)),
            ("player_0_button_dup\\default", "player_0_button_dup", sdl_hat("up")),
            ("player_0_button_ddown\\default", "player_0_button_ddown", sdl_hat("down")),
            ("player_0_button_dleft\\default", "player_0_button_dleft", sdl_hat("left")),
            ("player_0_button_dright\\default", "player_0_button_dright", sdl_hat("right")),
            ("player_0_lstick\\default", "player_0_lstick", sdl_stick(0, 1)),
        ];
        for (def_key, key, val) in bindings {
            controls_kv.push((def_key, "false".into()));
            controls_kv.push((key, val));
        }
        controls_kv.push(("player_0_rstick\\default", "false".into()));
        controls_kv.push(("player_0_rstick", sdl_stick(3, 4)));
    }

    fn as_refs<'a>(pairs: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
        pairs.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }
    patch_ini_section(&mut lines, "Renderer", &as_refs(&renderer_kv));
    if !system_kv.is_empty() {
        patch_ini_section(&mut lines, "System", &as_refs(&system_kv));
    }
    patch_ini_section(&mut lines, "Controls", &as_refs(&controls_kv));

    let mut out = lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn patch_ini_section(lines: &mut Vec<String>, section: &str, pairs: &[(&str, &str)]) {
    let header = format!("[{section}]");
    let section_start = lines.iter().position(|l| l.trim() == header);
    let Some(start) = section_start else {
        if !lines.is_empty() && !lines.last().unwrap().is_empty() {
            lines.push(String::new());
        }
        lines.push(header);
        for (k, v) in pairs {
            lines.push(format!("{k}={v}"));
        }
        return;
    };
    let mut section_end = lines.len();
    for (idx, line) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section_end = idx;
            break;
        }
    }
    for &(key, value) in pairs {
        let prefix = format!("{key}=");
        if let Some(pos) = lines[start + 1..section_end]
            .iter()
            .position(|l| l.trim_start().starts_with(&prefix))
        {
            lines[start + 1 + pos] = format!("{key}={value}");
        } else {
            lines.insert(section_end, format!("{key}={value}"));
            section_end += 1;
        }
    }
}

pub fn install_switch_keys(sources: &[PathBuf]) -> Result<SwitchKeysReport, String> {
    let home = platform::home().ok_or("Could not determine home directory")?;
    install_switch_keys_in(&home, sources)
}

pub(crate) fn install_switch_keys_in(
    home: &Path,
    sources: &[PathBuf],
) -> Result<SwitchKeysReport, String> {
    if sources.is_empty() {
        return Err("Select prod.keys (or a keys .zip archive)".into());
    }
    let mut extracted: Vec<(String, Vec<u8>)> = Vec::new();
    for src in sources {
        let ext = src
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "zip" {
            let file = fs::File::open(src)
                .map_err(|e| format!("Could not open {}: {e}", src.display()))?;
            let mut archive = zip::ZipArchive::new(file)
                .map_err(|e| format!("Invalid zip archive {}: {e}", src.display()))?;
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
                if entry.is_dir() {
                    continue;
                }
                let entry_name = entry.name().map_err(|e| e.to_string())?;
                let name = Path::new(entry_name.as_ref())
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(name.as_str(), "prod.keys" | "title.keys") {
                    let mut buf = Vec::new();
                    entry
                        .by_ref()
                        .take(4 * 1024 * 1024)
                        .read_to_end(&mut buf)
                        .map_err(|e| e.to_string())?;
                    validate_keys_bytes(&name, &buf)?;
                    extracted.push((name, buf));
                }
            }
        } else {
            let name = src
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let target_name = if name.ends_with(".keys") {
                if name.contains("title") {
                    "title.keys".to_owned()
                } else {
                    "prod.keys".to_owned()
                }
            } else {
                return Err(format!(
                    "Expected a .keys file or .zip archive, got {}",
                    src.display()
                ));
            };
            let buf = fs::read(src)
                .map_err(|e| format!("Could not read {}: {e}", src.display()))?;
            validate_keys_bytes(&target_name, &buf)?;
            extracted.push((target_name, buf));
        }
    }
    if extracted.is_empty() {
        return Err("No prod.keys or title.keys files were found".into());
    }
    let targets: Vec<PathBuf> = switch_keys_dirs(home)
        .into_iter()
        .map(|(_, dir)| dir)
        .collect();
    for dir in &targets {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        for (name, bytes) in &extracted {
            write_atomic(&dir.join(name), bytes)?;
        }
    }
    let files_installed: Vec<String> = extracted.into_iter().map(|(n, _)| n).collect();
    Ok(SwitchKeysReport {
        files_installed,
        target_dirs: targets,
    })
}

fn validate_keys_bytes(name: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err(format!("{name} is empty"));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("{name} is not a valid text key file"))?;
    let has_entry = text.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && trimmed.contains('=')
    });
    if !has_entry {
        return Err(format!("{name} does not look like a valid Switch key file"));
    }
    Ok(())
}

pub fn install_switch_firmware(source: &Path) -> Result<usize, String> {
    let home = platform::home().ok_or("Could not determine home directory")?;
    install_switch_firmware_in(&home, source)
}

pub(crate) fn install_switch_firmware_in(home: &Path, source: &Path) -> Result<usize, String> {
    let targets: Vec<PathBuf> = switch_firmware_dirs(home)
        .into_iter()
        .map(|(_, dir)| dir)
        .collect();
    let mut installed = 0usize;

    if source.is_dir() {
        let mut nca_files = Vec::new();
        collect_nca_files(source, 0, &mut nca_files);
        if nca_files.is_empty() {
            return Err("No .nca firmware files found in selected folder".into());
        }
        for dir in &targets {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        for file in &nca_files {
            let Some(name) = file.file_name() else {
                continue;
            };
            let bytes = fs::read(file).map_err(|e| e.to_string())?;
            for dir in &targets {
                write_atomic(&dir.join(name), &bytes)?;
            }
            installed += 1;
        }
    } else {
        let file = fs::File::open(source)
            .map_err(|e| format!("Could not open {}: {e}", source.display()))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| format!("Firmware must be a .zip archive or folder ({e})"))?;
        for dir in &targets {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let file_name = {
                let entry_name = entry.name().map_err(|e| e.to_string())?;
                let Some(name) = Path::new(entry_name.as_ref())
                    .file_name()
                    .and_then(|s| s.to_str())
                else {
                    continue;
                };
                if !name.to_ascii_lowercase().ends_with(".nca") {
                    continue;
                }
                name.to_owned()
            };
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            for dir in &targets {
                write_atomic(&dir.join(&file_name), &buf)?;
            }
            installed += 1;
        }
        if installed == 0 {
            return Err("No .nca firmware files found inside the archive".into());
        }
    }

    Ok(installed)
}

fn collect_nca_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_nca_files(&path, depth + 1, out);
        } else if path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("nca"))
        {
            out.push(path);
        }
    }
}

pub fn import_games(
    data_dir: &Path,
    def_id: &str,
    sources: &[PathBuf],
) -> Result<ImportGamesReport, String> {
    let home = platform::home().ok_or("Could not determine home directory")?;
    import_games_in(data_dir, &home, def_id, sources)
}

pub(crate) fn import_games_in(
    data_dir: &Path,
    home: &Path,
    def_id: &str,
    sources: &[PathBuf],
) -> Result<ImportGamesReport, String> {
    if sources.is_empty() {
        return Err("Select one or more game files or folders".into());
    }
    let def = definition(def_id).ok_or_else(|| format!("Unknown emulator {def_id}"))?;
    let profile = definition_profile(def_id, "").ok_or("Emulator has no default profile")?;

    let mut store = sideload::load(data_dir);
    let mut report = ImportGamesReport::default();

    let detected = detect_emulators_with_data(&SystemEnv, Some(data_dir))
        .into_iter()
        .find(|d| d.definition_id == def_id);

    let default_roms_dir = home.join("Games/ROMs").join(profile.platform_id);
    let ensure_folder = |dir: &Path, store: &mut sideload::SideloadStore| -> bool {
        let dir_str = dir.to_string_lossy().into_owned();
        if store
            .rom_folders
            .iter()
            .any(|f| f.emulator_id == def_id && Path::new(&f.directory) == dir)
        {
            return false;
        }
        let (launch_kind, executable, flatpak_id) = match &detected {
            Some(d) => (d.launch_kind, d.executable.clone(), d.flatpak_id.clone()),
            None => (
                LaunchKind::Native,
                def.linux_binaries.first().copied().unwrap_or(def.id).to_owned(),
                None,
            ),
        };
        store.rom_folders.push(sideload::RomFolder {
            id: sideload::new_id(),
            name: format!("{} ({})", profile.platform_name, def.name),
            emulator_id: def_id.to_owned(),
            profile_id: profile.id.to_owned(),
            emulator_name: def.name.to_owned(),
            platform_name: profile.platform_name.to_owned(),
            launch_kind,
            executable,
            flatpak_id,
            args_template: profile.arguments.to_owned(),
            directory: dir_str,
            extensions: profile.extensions.iter().map(|s| (*s).to_owned()).collect(),
            rom_glob: None,
            scan_subfolders: true,
            os: Os::host(),
        });
        true
    };

    for src in sources {
        if src.is_dir() {
            if def_id == "cemu"
                && let Some(title_id) = wiiu_folder_title_id(src)
                && (title_id.starts_with("0005000E") || title_id.starts_with("0005000C"))
            {
                let high = &title_id[..8].to_ascii_lowercase();
                let low = &title_id[8..16].to_ascii_lowercase();
                let dest = cemu_data_dir(home).join("mlc01/usr/title").join(high).join(low);
                copy_dir_recursive(src, &dest)?;
                report.wiiu_content_installed += 1;
                report.notes.push(format!(
                    "Installed Wii U {} ({title_id}) into Cemu mlc01",
                    if title_id.starts_with("0005000E") {
                        "Update"
                    } else {
                        "DLC"
                    }
                ));
                continue;
            }
            if ensure_folder(src, &mut store) {
                report.folders_registered += 1;
            }
            if let Some(folder) = store
                .rom_folders
                .iter()
                .find(|f| f.emulator_id == def_id && Path::new(&f.directory) == src)
            {
                report.roms_added += super::scan::scan_directory(
                    Path::new(&folder.directory),
                    &folder.extensions,
                    folder.rom_glob.as_deref(),
                    folder.scan_subfolders,
                )
                .len();
            }
        } else if src.is_file() {
            let ext = src
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !profile.extensions.is_empty()
                && !profile.extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext))
            {
                return Err(format!(
                    "{} is not a supported {} file",
                    src.display(),
                    profile.platform_name
                ));
            }
            let target_dir = store
                .rom_folders
                .iter()
                .find(|f| f.emulator_id == def_id)
                .map(|f| PathBuf::from(&f.directory))
                .unwrap_or_else(|| default_roms_dir.clone());
            fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
            if ensure_folder(&target_dir, &mut store) {
                report.folders_registered += 1;
            }
            let file_name = src.file_name().ok_or("Invalid file name")?;
            let dest = target_dir.join(file_name);
            if dest != *src {
                fs::copy(src, &dest).map_err(|e| {
                    format!("Could not copy {} to {}: {e}", src.display(), dest.display())
                })?;
            }
            report.roms_added += 1;
        }
    }

    sideload::save(data_dir, &store)?;
    Ok(report)
}

fn wiiu_folder_title_id(dir: &Path) -> Option<String> {
    let meta = fs::read_to_string(dir.join("meta/meta.xml")).ok()?;
    let doc = roxmltree::Document::parse(&meta).ok()?;
    let id = doc
        .descendants()
        .find(|n| n.has_tag_name("title_id"))?
        .text()?
        .trim()
        .to_ascii_uppercase();
    (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Invalid destination path")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    io::Write::write_all(&mut temp, bytes).map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cemu_settings_patch_fixes_empty_audio_and_preserves_existing_nodes() {
        let existing = r#"<?xml version="1.0" encoding="UTF-8"?>
<content>
    <GamePaths>
        <Entry>/home/deck/ROMs/wiiu</Entry>
    </GamePaths>
    <Audio>
        <api>0</api>
        <TVDevice></TVDevice>
    </Audio>
</content>
"#;
        let patched = patch_cemu_settings_xml(Some(existing));
        assert!(patched.contains("<Entry>/home/deck/ROMs/wiiu</Entry>"));
        assert!(patched.contains("<api>1</api>"));
        assert!(patched.contains("<TVDevice>default</TVDevice>"));
        assert!(patched.contains("<TVVolume>100</TVVolume>"));
        assert!(patched.contains("<AsyncCompile>true</AsyncCompile>"));
    }

    #[test]
    fn cemu_steam_deck_controller_has_strictly_one_controller_block() {
        let xml = cemu_steam_deck_controller_xml(true);
        assert_eq!(xml.matches("<controller>").count(), 1);
        assert!(xml.contains("0_030079f6de280000ff11000001000000"));
        assert!(xml.contains("<mapping>1</mapping><button>0</button>"));

        let swapped = cemu_steam_deck_controller_xml(false);
        assert_eq!(swapped.matches("<controller>").count(), 1);
        assert!(swapped.contains("<mapping>1</mapping><button>1</button>"));
    }

    #[test]
    fn eden_config_patch_preserves_unrelated_settings_and_sets_deck_defaults() {
        let existing = "[UI]\nfullscreen=true\n\n[Renderer]\nbackend=0\n";
        let patched = patch_eden_qt_config(Some(existing), true);
        assert!(patched.contains("fullscreen=true"));
        assert!(patched.contains("backend=1"));
        assert!(patched.contains("use_docked_mode=false"));
        assert!(patched.contains("player_0_connected=true"));
        assert!(patched.contains("player_0_button_a\\default=false"));
        assert!(patched.contains("player_0_button_zl\\default=false"));
        assert!(patched.contains("player_0_button_dup\\default=false"));
        assert!(patched.contains("player_0_lstick\\default=false"));
        assert!(patched.contains("player_0_rstick\\default=false"));
        assert!(patched.contains("player_0_lstick=\"axis_x:0,axis_y:1"));
        assert!(patched.contains("player_0_rstick=\"axis_x:3,axis_y:4"));
        assert!(patched.contains("player_0_button_zl=\"axis:2,direction:+"));
        assert!(patched.contains("player_0_button_zr=\"axis:5,direction:+"));
    }

    #[test]
    fn sdl_guid_matches_steam_virtual_gamepad_and_live_controller_sync_updates_configs() {
        assert_eq!(
            sdl_joystick_guid(0x0003, 0x28de, 0x11ff, 0x0001, "Microsoft X-Box 360 pad 0"),
            "030079f6de280000ff11000001000000"
        );

        let sys = tempfile::tempdir().unwrap();
        let make_pad = |ev: &str, vid: &str, pid: &str, name: &str| {
            let dev = sys.path().join(ev).join("device");
            fs::create_dir_all(dev.join("id")).unwrap();
            fs::create_dir_all(dev.join("capabilities")).unwrap();
            fs::write(dev.join("id/bustype"), "0003\n").unwrap();
            fs::write(dev.join("id/vendor"), format!("{vid}\n")).unwrap();
            fs::write(dev.join("id/product"), format!("{pid}\n")).unwrap();
            fs::write(dev.join("id/version"), "0001\n").unwrap();
            fs::write(dev.join("name"), format!("{name}\n")).unwrap();
            fs::write(dev.join("capabilities/key"), "1000000000000 0 0 0 0\n").unwrap();
        };
        make_pad("event5", "045e", "028e", "Xbox 360 Controller");
        make_pad("event6", "28de", "1205", "Steam Deck");
        let detected = detect_active_sdl_controller(sys.path()).unwrap();
        assert_eq!(detected.display_name, "Steam Deck");

        let home = tempfile::tempdir().unwrap();
        configure_emulator_with_controller(
            home.path(),
            "cemu",
            true,
            true,
            &SdlController::steam_virtual_gamepad(),
        )
        .unwrap();
        configure_emulator_with_controller(
            home.path(),
            "eden",
            true,
            true,
            &SdlController::steam_virtual_gamepad(),
        )
        .unwrap();

        assert!(sync_controller_for_launch_in(home.path(), "Cemu", &detected).unwrap());
        assert!(sync_controller_for_launch_in(home.path(), "Eden", &detected).unwrap());

        let cemu_xml =
            fs::read_to_string(home.path().join(".config/Cemu/controllerProfiles/controller0.xml"))
                .unwrap();
        assert!(cemu_xml.contains(&format!("<uuid>0_{}</uuid>", detected.guid)));
        assert!(cemu_xml.contains("<display_name>Steam Deck</display_name>"));

        let eden_ini = fs::read_to_string(home.path().join(".config/eden/qt-config.ini")).unwrap();
        assert!(eden_ini.contains(&format!("guid:{}", detected.guid)));
        assert!(!eden_ini.contains("030079f6de280000ff11000001000000"));
    }

    #[test]
    fn switch_keys_install_validates_and_copies_into_eden_and_ryubing() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("prod.keys");
        fs::write(&src, "master_key_00 = 0123456789abcdef\n").unwrap();
        let home = dir.path().join("home");
        let report = install_switch_keys_in(&home, &[src]).unwrap();
        assert_eq!(report.files_installed, vec!["prod.keys"]);
        assert!(home.join(".local/share/eden/keys/prod.keys").is_file());
        assert!(home.join(".config/Ryujinx/system/prod.keys").is_file());
    }

    #[test]
    fn wiiu_update_folder_installs_into_cemu_mlc01() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let home = dir.path().join("home");
        let upd = dir.path().join("BotW [Update]");
        fs::create_dir_all(upd.join("meta")).unwrap();
        fs::create_dir_all(upd.join("content")).unwrap();
        fs::write(
            upd.join("meta/meta.xml"),
            "<menu><title_id type=\"hexBinary\" length=\"8\">0005000E101C9500</title_id></menu>",
        )
        .unwrap();
        fs::write(upd.join("content/patch.bin"), b"ok").unwrap();

        let report = import_games_in(&data, &home, "cemu", &[upd]).unwrap();
        assert_eq!(report.wiiu_content_installed, 1);
        assert!(
            home.join(".local/share/Cemu/mlc01/usr/title/0005000e/101c9500/content/patch.bin")
                .is_file()
        );
    }

    #[test]
    fn auto_discovers_cemu_settings_mlc01_and_eden_gamedirs() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();

        let cemu_roms = home.join("wiiu-roms");
        fs::create_dir_all(&cemu_roms).unwrap();
        fs::write(cemu_roms.join("Mario Kart 8.wua"), b"wua").unwrap();

        let mlc_game = home.join(".local/share/Cemu/mlc01/usr/title/00050000/101c9400");
        fs::create_dir_all(mlc_game.join("code")).unwrap();
        fs::create_dir_all(mlc_game.join("meta")).unwrap();
        fs::write(mlc_game.join("code/U-King.rpx"), b"rpx").unwrap();
        fs::write(
            mlc_game.join("meta/meta.xml"),
            "<menu><title_id>00050000101C9400</title_id><longname_en>The Legend of Zelda: Breath of the Wild</longname_en></menu>",
        )
        .unwrap();

        let cemu_cfg = home.join(".config/Cemu");
        fs::create_dir_all(&cemu_cfg).unwrap();
        fs::write(
            cemu_cfg.join("settings.xml"),
            format!(
                "<content><GamePaths><Entry>{}</Entry></GamePaths></content>",
                cemu_roms.display()
            ),
        )
        .unwrap();

        let switch_roms = home.join("switch-roms");
        fs::create_dir_all(&switch_roms).unwrap();
        fs::write(switch_roms.join("Super Mario Odyssey.nsp"), b"nsp").unwrap();

        let eden_cfg = home.join(".var/app/dev.eden_emu.eden/config/eden");
        fs::create_dir_all(&eden_cfg).unwrap();
        fs::write(
            eden_cfg.join("qt-config.ini"),
            format!(
                "[UI]\nPaths\\gamedirs\\1\\path=SDMC\nPaths\\gamedirs\\2\\path={}\n",
                switch_roms.display()
            ),
        )
        .unwrap();

        let detected = vec![
            super::super::detect::DetectedEmulator {
                definition_id: "cemu".into(),
                name: "Cemu".into(),
                executable: "/usr/bin/cemu".into(),
                launch_kind: LaunchKind::Native,
                flatpak_id: None,
                source: "PATH".into(),
            },
            super::super::detect::DetectedEmulator {
                definition_id: "eden".into(),
                name: "Eden".into(),
                executable: "flatpak".into(),
                launch_kind: LaunchKind::Flatpak,
                flatpak_id: Some("dev.eden_emu.eden".into()),
                source: "Flatpak".into(),
            },
        ];

        let folders = auto_discovered_rom_folders_in(home, &detected);
        let mut found_titles: Vec<String> = folders
            .iter()
            .flat_map(crate::sideload::scan_folder_roms)
            .map(|r| r.title)
            .collect();
        found_titles.sort();
        assert_eq!(
            found_titles,
            vec![
                "Mario Kart 8",
                "Super Mario Odyssey",
                "The Legend of Zelda: Breath of the Wild",
            ]
        );
    }

    #[test]
    fn detects_eden_gui_defaults_custom_nand_and_cemu_named_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let data = home.join("raesir-data");

        let custom_nand = home.join("custom-nand");
        fs::create_dir_all(custom_nand.join("system/Contents/registered")).unwrap();
        fs::write(
            custom_nand.join("system/Contents/registered/00000001.nca"),
            b"nca",
        )
        .unwrap();

        let eden_keys = home.join(".local/share/eden/keys");
        fs::create_dir_all(&eden_keys).unwrap();
        fs::write(eden_keys.join("prod.keys"), b"key=1\n").unwrap();

        let eden_cfg = home.join(".config/eden");
        fs::create_dir_all(&eden_cfg).unwrap();
        fs::write(
            eden_cfg.join("qt-config.ini"),
            format!(
                "[Data Storage]\nnand_directory={}\n[Controls]\nplayer_0_connected\\default=true\nplayer_0_lstick=\"engine:sdl,port:0\"\n[UI]\nPaths%5Cgamedirs%5C1%5Cpath=~/switch-roms\n",
                custom_nand.display()
            ),
        )
        .unwrap();

        assert_eq!(
            parse_eden_game_dirs(
                &fs::read_to_string(eden_cfg.join("qt-config.ini")).unwrap(),
                home
            ),
            vec![home.join("switch-roms")]
        );
        assert!(eden_ini_has_controller(
            &fs::read_to_string(eden_cfg.join("qt-config.ini")).unwrap()
        ));
        assert!(eden_firmware_candidates(home, None).iter().any(|d| dir_has_nca_files(d)));
        assert!(eden_keys_candidates(home, None).iter().any(|d| dir_has_prod_keys(d)));

        let cemu_cfg = home.join(".config/Cemu");
        fs::create_dir_all(cemu_cfg.join("controllerProfiles")).unwrap();
        fs::write(
            cemu_cfg.join("settings.xml"),
            "<content><Audio><api>1</api></Audio></content>",
        )
        .unwrap();
        fs::write(
            cemu_cfg.join("controllerProfiles/MyDeck.xml"),
            "<emulated_controller><controller><mappings></mappings></controller></emulated_controller>",
        )
        .unwrap();

        let cemu_status = inspect_setup_in(&data, Some(home), "cemu", true);
        assert_eq!(cemu_status.audio_ready, Some(true));
        assert_eq!(cemu_status.controller_ready, Some(true));
    }
}
