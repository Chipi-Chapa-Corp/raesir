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
    if std::env::var("SteamDeck").as_deref() == Ok("1") {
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
    } else {
        is_host_home
            .then(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
            .flatten()
            .unwrap_or_else(|| home.join(".config"))
    }
}

fn xdg_data_dir(home: &Path) -> PathBuf {
    let is_host_home = platform::home().as_deref() == Some(home);
    if cfg!(windows) {
        is_host_home
            .then(|| std::env::var_os("APPDATA").map(PathBuf::from))
            .flatten()
            .unwrap_or_else(|| home.join("AppData/Roaming"))
    } else {
        is_host_home
            .then(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
            .flatten()
            .unwrap_or_else(|| home.join(".local/share"))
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
    xdg_config_dir(home).join("Cemu")
}

pub fn cemu_data_dir(home: &Path) -> PathBuf {
    xdg_data_dir(home).join("Cemu")
}

pub fn eden_config_dir(home: &Path) -> PathBuf {
    xdg_config_dir(home).join("eden")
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
    let folders: Vec<_> = store
        .rom_folders
        .iter()
        .filter(|f| f.emulator_id == def_id)
        .collect();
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

    if is_switch_emulator(def_id) {
        let key_dir = switch_keys_dirs(home)
            .into_iter()
            .find(|(id, _)| *id == def_id)
            .map(|(_, p)| p);
        status.keys_installed = Some(
            key_dir.is_some_and(|dir| dir.join("prod.keys").is_file()),
        );
        let fw_dir = switch_firmware_dirs(home)
            .into_iter()
            .find(|(id, _)| *id == def_id)
            .map(|(_, p)| p);
        status.firmware_installed = Some(fw_dir.is_some_and(|dir| dir_has_nca_files(&dir)));
        if def_id == "eden" {
            let ini = eden_config_dir(home).join("qt-config.ini");
            let ready = fs::read_to_string(&ini)
                .ok()
                .is_some_and(|text| text.contains("player_0_connected=true"));
            status.controller_ready = Some(ready);
        }
    } else if def_id == "cemu" {
        let cfg = cemu_config_dir(home);
        let settings = fs::read_to_string(cfg.join("settings.xml")).ok();
        let audio_ok = settings.as_deref().is_some_and(|xml| {
            xml.contains("<TVDevice>")
                && !xml.contains("<TVDevice></TVDevice>")
                && !xml.contains("<TVDevice/>")
        });
        status.audio_ready = Some(audio_ok);
        let ctrl_xml = fs::read_to_string(cfg.join("controllerProfiles/controller0.xml")).ok();
        let ctrl_ok = ctrl_xml.as_deref().is_some_and(|xml| {
            xml.matches("<controller>").count() == 1 && xml.contains("<mappings>")
        });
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
                let xml = cemu_steam_deck_controller_xml(physical_abxy);
                write_atomic(&ctrl_path, xml.as_bytes())?;
                applied.push("Cemu Steam Deck controller profile configured".into());
            }
        }
        "eden" => {
            let cfg_dir = eden_config_dir(home);
            fs::create_dir_all(&cfg_dir).map_err(|e| e.to_string())?;
            let ini_path = cfg_dir.join("qt-config.ini");
            let existing = fs::read_to_string(&ini_path).ok();
            let patched = patch_eden_qt_config(existing.as_deref(), deck_mode);
            write_atomic(&ini_path, patched.as_bytes())?;
            if deck_mode {
                applied.push("Eden Vulkan, Handheld mode & Steam Deck controller configured".into());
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

/// Cemu's `EmulatedController::load` overwrites `m_mappings` with the last
/// `<controller>` block, so emitting strictly one Steam Virtual Gamepad block
/// guarantees Gaming Mode input works reliably on Steam Deck.
pub fn cemu_steam_deck_controller_xml(physical_abxy: bool) -> String {
    let (btn_a, btn_b, btn_x, btn_y) = if physical_abxy {
        (0, 1, 2, 3)
    } else {
        (1, 0, 3, 2)
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<emulated_controller>
    <type>Wii U GamePad</type>
    <profile>SteamDeck</profile>
    <controller>
        <api>SDLController</api>
        <uuid>0_030079f6de280000ff11000001000000</uuid>
        <display_name>Steam Virtual Gamepad</display_name>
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

fn patch_eden_qt_config(existing: Option<&str>, deck_mode: bool) -> String {
    let mut lines: Vec<String> = existing
        .unwrap_or("")
        .lines()
        .map(str::to_owned)
        .collect();

    let mut renderer_kv = vec![
        ("backend\\default", "false"),
        ("backend", "1"),
        ("use_asynchronous_shaders\\default", "false"),
        ("use_asynchronous_shaders", "true"),
    ];
    let mut system_kv = Vec::new();
    let mut controls_kv = vec![
        ("player_0_connected\\default", "false"),
        ("player_0_connected", "true"),
        ("player_0_type\\default", "false"),
        ("player_0_type", "0"),
    ];
    if deck_mode {
        system_kv.push(("use_docked_mode\\default", "false"));
        system_kv.push(("use_docked_mode", "false"));
        renderer_kv.push(("resolution_setup\\default", "false"));
        renderer_kv.push(("resolution_setup", "2"));
        controls_kv.push((
            "player_0_button_a",
            "\"button:0,guid:030079f6de280000ff11000001000000,port:0,engine:sdl\"",
        ));
        controls_kv.push((
            "player_0_button_b",
            "\"button:1,guid:030079f6de280000ff11000001000000,port:0,engine:sdl\"",
        ));
        controls_kv.push((
            "player_0_button_x",
            "\"button:2,guid:030079f6de280000ff11000001000000,port:0,engine:sdl\"",
        ));
        controls_kv.push((
            "player_0_button_y",
            "\"button:3,guid:030079f6de280000ff11000001000000,port:0,engine:sdl\"",
        ));
    }

    patch_ini_section(&mut lines, "Renderer", &renderer_kv);
    if !system_kv.is_empty() {
        patch_ini_section(&mut lines, "System", &system_kv);
    }
    patch_ini_section(&mut lines, "Controls", &controls_kv);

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
}
