use crate::{ferestre, platform, storage};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRoots {
    pub desktop: Option<PathBuf>,
    pub applications: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRequest {
    pub game_key: String,
    pub title: String,
    pub exe: PathBuf,
    pub in_flatpak: bool,
    pub icon_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreatedShortcuts {
    pub desktop: Option<PathBuf>,
    pub menu: Option<PathBuf>,
    pub icon: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsLink {
    pub target: PathBuf,
    pub arguments: String,
    pub working_dir: Option<PathBuf>,
    pub icon: Option<(PathBuf, i32)>,
    pub description: String,
}

const LNK_HEADER_SIZE: u32 = 0x4C;
const LNK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x46,
];
const FLAG_HAS_LINK_INFO: u32 = 1 << 1;
const FLAG_HAS_NAME: u32 = 1 << 2;
const FLAG_HAS_WORKING_DIR: u32 = 1 << 4;
const FLAG_HAS_ARGUMENTS: u32 = 1 << 5;
const FLAG_HAS_ICON_LOCATION: u32 = 1 << 6;
const FLAG_IS_UNICODE: u32 = 1 << 7;
const FLAG_HAS_EXP_STRING: u32 = 1 << 9;
const SW_SHOWNORMAL: u32 = 1;
const EXP_ENV_PROPS_SIG: u32 = 0xA000_0001;
const EXP_ENV_PROPS_SIZE: u32 = 0x0000_0314;

pub fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_space = false;
    for ch in name.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    let trimmed = out.trim().trim_end_matches(['.', ' ']).to_owned();
    if trimmed.is_empty() || is_windows_reserved(&trimmed) {
        return if trimmed.is_empty() {
            "Game".into()
        } else {
            format!("{trimmed}_")
        };
    }
    trimmed
}

fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn sanitize_key_stem(key: &str) -> String {
    let stem: String = key
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if stem.is_empty() {
        "game".into()
    } else {
        stem
    }
}

pub fn launch_uri(key: &str) -> String {
    format!("raesir://launch/{}", percent_encode(key))
}

pub fn parse_launch_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("raesir://")
        .or_else(|| {
            trimmed
                .get(..9)
                .filter(|prefix| prefix.eq_ignore_ascii_case("raesir://"))
                .map(|_| &trimmed[9..])
        })?;
    let key = rest
        .strip_prefix("launch/")
        .or_else(|| {
            rest.get(..7)
                .filter(|prefix| prefix.eq_ignore_ascii_case("launch/"))
                .map(|_| &rest[7..])
        })?;
    let key = key.split(['?', '#']).next().unwrap_or(key).trim_end_matches('/');
    let decoded = percent_decode(key)?;
    (!decoded.is_empty()).then_some(decoded)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn own_exe() -> Result<PathBuf, String> {
    if let Some(appimage) = env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(appimage));
    }
    env::current_exe().map_err(|e| format!("Could not locate Raesir executable: {e}"))
}

pub fn in_flatpak() -> bool {
    cfg!(feature = "flatpak") || is_flatpak_runtime()
}

pub fn is_flatpak_runtime() -> bool {
    is_flatpak_env(
        cfg!(target_os = "linux") && Path::new("/.flatpak-info").exists(),
        env::var("FLATPAK_ID").ok().as_deref(),
    )
}

pub fn is_flatpak_env(flatpak_info_exists: bool, flatpak_id: Option<&str>) -> bool {
    flatpak_info_exists || flatpak_id.is_some_and(|id| !id.trim().is_empty())
}

pub fn quote_desktop_exec_arg(arg: &str) -> String {
    let needs_quotes = arg.is_empty()
        || arg.chars().any(|c| {
            matches!(
                c,
                ' ' | '\t'
                    | '\n'
                    | '"'
                    | '\''
                    | '\\'
                    | '>'
                    | '<'
                    | '~'
                    | '|'
                    | '&'
                    | ';'
                    | '$'
                    | '*'
                    | '?'
                    | '#'
                    | '('
                    | ')'
                    | '`'
            )
        });
    let arg = arg.replace('%', "%%");
    if !needs_quotes {
        return arg;
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out.replace('\\', "\\\\")
}

fn escape_desktop_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

pub fn desktop_exec_line(exe: &Path, in_flatpak: bool, game_key: &str) -> String {
    let uri = launch_uri(game_key);
    if in_flatpak {
        format!(
            "flatpak run {} {}",
            storage::APP_ID,
            quote_desktop_exec_arg(&uri)
        )
    } else {
        format!(
            "{} {}",
            quote_desktop_exec_arg(&exe.to_string_lossy()),
            quote_desktop_exec_arg(&uri)
        )
    }
}

pub fn desktop_entry_text(title: &str, exec: &str, icon: Option<&str>) -> String {
    let icon = icon.unwrap_or(storage::APP_ID);
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={exec}\nIcon={}\nTerminal=false\nCategories=Game;\nStartupNotify=true\n",
        escape_desktop_value(title),
        escape_desktop_value(icon),
    )
}

pub fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                backslashes = 0;
                out.push('"');
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

pub fn ico_from_png(png: &[u8]) -> Option<Vec<u8>> {
    const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if png.len() < 24 || !png.starts_with(PNG_SIG) || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return None;
    }
    let size = u32::try_from(png.len()).ok()?;
    let dim_byte = |d: u32| (d % 256) as u8;
    let mut out = Vec::with_capacity(22 + png.len());
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    out.extend_from_slice(&[dim_byte(width), dim_byte(height), 0, 0, 1, 0, 32, 0]);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(png);
    Some(out)
}

pub fn windows_link(request: &ShortcutRequest) -> WindowsLink {
    let uri = launch_uri(&request.game_key);
    WindowsLink {
        target: request.exe.clone(),
        arguments: quote_windows_arg(&uri),
        working_dir: request.exe.parent().map(Path::to_path_buf),
        icon: Some((
            request.icon_path.clone().unwrap_or_else(|| request.exe.clone()),
            0,
        )),
        description: request.title.clone(),
    }
}

pub fn encode_lnk(link: &WindowsLink) -> Result<Vec<u8>, String> {
    let target = link.target.to_string_lossy();
    if target.is_empty() {
        return Err("Shortcut target path cannot be empty".into());
    }
    let mut flags = FLAG_HAS_LINK_INFO | FLAG_IS_UNICODE | FLAG_HAS_EXP_STRING;
    if !link.description.is_empty() {
        flags |= FLAG_HAS_NAME;
    }
    if link.working_dir.is_some() {
        flags |= FLAG_HAS_WORKING_DIR;
    }
    if !link.arguments.is_empty() {
        flags |= FLAG_HAS_ARGUMENTS;
    }
    if link.icon.is_some() {
        flags |= FLAG_HAS_ICON_LOCATION;
    }

    let mut out = Vec::with_capacity(1024);
    out.extend_from_slice(&LNK_HEADER_SIZE.to_le_bytes());
    out.extend_from_slice(&LNK_CLSID);
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // FileAttributes
    out.extend_from_slice(&[0u8; 24]); // CreationTime, AccessTime, WriteTime
    out.extend_from_slice(&0u32.to_le_bytes()); // FileSize
    let icon_index = link.icon.as_ref().map_or(0i32, |(_, idx)| *idx);
    out.extend_from_slice(&icon_index.to_le_bytes());
    out.extend_from_slice(&SW_SHOWNORMAL.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // HotKey
    out.extend_from_slice(&[0u8; 10]); // Reserved1, Reserved2, Reserved3
    debug_assert_eq!(out.len(), LNK_HEADER_SIZE as usize);

    write_link_info(&mut out, &target);

    if !link.description.is_empty() {
        let truncated: String = link.description.chars().take(259).collect();
        write_counted_utf16(&mut out, &truncated);
    }
    if let Some(dir) = &link.working_dir {
        write_counted_utf16(&mut out, &dir.to_string_lossy());
    }
    if !link.arguments.is_empty() {
        write_counted_utf16(&mut out, &link.arguments);
    }
    if let Some((icon_path, _)) = &link.icon {
        write_counted_utf16(&mut out, &icon_path.to_string_lossy());
    }

    write_env_data_block(&mut out, &target);
    out.extend_from_slice(&0u32.to_le_bytes()); // TerminalBlock
    Ok(out)
}

fn write_link_info(out: &mut Vec<u8>, target: &str) {
    let ansi_bytes: Vec<u8> = target
        .bytes()
        .map(|b| if b == 0 { b'?' } else { b })
        .chain([0])
        .collect();
    let utf16_units: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let utf16_bytes_len = utf16_units.len() * 2;

    let header_size: u32 = 0x24;
    let volume_id_size: u32 = 17; // 16-byte header + NUL volume label
    let volume_id_offset = header_size;
    let local_base_path_offset = volume_id_offset + volume_id_size;
    let common_path_suffix_offset = local_base_path_offset + ansi_bytes.len() as u32;
    let local_base_path_offset_unicode = common_path_suffix_offset + 1;
    let common_path_suffix_offset_unicode =
        local_base_path_offset_unicode + utf16_bytes_len as u32;
    let total_size = common_path_suffix_offset_unicode + 2;

    out.extend_from_slice(&total_size.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
    out.extend_from_slice(&volume_id_offset.to_le_bytes());
    out.extend_from_slice(&local_base_path_offset.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // CommonNetworkRelativeLinkOffset
    out.extend_from_slice(&common_path_suffix_offset.to_le_bytes());
    out.extend_from_slice(&local_base_path_offset_unicode.to_le_bytes());
    out.extend_from_slice(&common_path_suffix_offset_unicode.to_le_bytes());

    // VolumeID
    out.extend_from_slice(&volume_id_size.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes()); // DRIVE_FIXED
    out.extend_from_slice(&0u32.to_le_bytes()); // DriveSerialNumber
    out.extend_from_slice(&16u32.to_le_bytes()); // VolumeLabelOffset
    out.push(0); // empty NUL-terminated volume label

    out.extend_from_slice(&ansi_bytes);
    out.push(0); // CommonPathSuffix (empty NUL)
    for unit in utf16_units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes()); // CommonPathSuffixUnicode (empty NUL)
}

fn write_counted_utf16(out: &mut Vec<u8>, value: &str) {
    let units: Vec<u16> = value.encode_utf16().collect();
    let count = u16::try_from(units.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&count.to_le_bytes());
    for unit in units.into_iter().take(count as usize) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn write_env_data_block(out: &mut Vec<u8>, target: &str) {
    out.extend_from_slice(&EXP_ENV_PROPS_SIZE.to_le_bytes());
    out.extend_from_slice(&EXP_ENV_PROPS_SIG.to_le_bytes());

    let mut ansi = [0u8; 260];
    for (slot, b) in ansi.iter_mut().take(259).zip(target.bytes()) {
        *slot = if b == 0 { b'?' } else { b };
    }
    out.extend_from_slice(&ansi);

    let mut wide = [0u16; 260];
    for (slot, unit) in wide.iter_mut().take(259).zip(target.encode_utf16()) {
        *slot = unit;
    }
    for unit in wide {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

pub fn decode_lnk(bytes: &[u8]) -> Result<WindowsLink, String> {
    if bytes.len() < LNK_HEADER_SIZE as usize {
        return Err("Shortcut file is too short".into());
    }
    let header_size = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    if header_size != LNK_HEADER_SIZE || bytes[4..20] != LNK_CLSID {
        return Err("Invalid Windows shortcut header".into());
    }
    let flags = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
    if flags & FLAG_IS_UNICODE == 0 {
        return Err("Unsupported non-Unicode shortcut".into());
    }
    let icon_index = i32::from_le_bytes(bytes[56..60].try_into().unwrap());
    let mut offset = LNK_HEADER_SIZE as usize;

    let mut target = PathBuf::new();
    if flags & FLAG_HAS_LINK_INFO != 0 {
        if offset + 4 > bytes.len() {
            return Err("Truncated LinkInfo".into());
        }
        let info_size = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        if offset + info_size > bytes.len() || info_size < 0x1C {
            return Err("Invalid LinkInfo size".into());
        }
        let info = &bytes[offset..offset + info_size];
        let info_header_size = u32::from_le_bytes(info[4..8].try_into().unwrap()) as usize;
        if info_header_size >= 0x24 && info.len() >= 0x24 {
            let unicode_offset = u32::from_le_bytes(info[28..32].try_into().unwrap()) as usize;
            if unicode_offset < info.len() {
                target = PathBuf::from(read_nul_utf16(&info[unicode_offset..]));
            }
        }
        if target.as_os_str().is_empty() {
            let ansi_offset = u32::from_le_bytes(info[16..20].try_into().unwrap()) as usize;
            if ansi_offset < info.len() {
                let end = info[ansi_offset..]
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(info.len() - ansi_offset);
                target = PathBuf::from(
                    String::from_utf8_lossy(&info[ansi_offset..ansi_offset + end]).into_owned(),
                );
            }
        }
        offset += info_size;
    }

    let description = if flags & FLAG_HAS_NAME != 0 {
        read_counted_utf16(bytes, &mut offset)?
    } else {
        String::new()
    };
    let working_dir = if flags & FLAG_HAS_WORKING_DIR != 0 {
        Some(PathBuf::from(read_counted_utf16(bytes, &mut offset)?))
    } else {
        None
    };
    let arguments = if flags & FLAG_HAS_ARGUMENTS != 0 {
        read_counted_utf16(bytes, &mut offset)?
    } else {
        String::new()
    };
    let icon = if flags & FLAG_HAS_ICON_LOCATION != 0 {
        Some((
            PathBuf::from(read_counted_utf16(bytes, &mut offset)?),
            icon_index,
        ))
    } else {
        None
    };

    Ok(WindowsLink {
        target,
        arguments,
        working_dir,
        icon,
        description,
    })
}

fn read_counted_utf16(bytes: &[u8], offset: &mut usize) -> Result<String, String> {
    if *offset + 2 > bytes.len() {
        return Err("Truncated shortcut string length".into());
    }
    let count = u16::from_le_bytes(bytes[*offset..*offset + 2].try_into().unwrap()) as usize;
    *offset += 2;
    let byte_len = count * 2;
    if *offset + byte_len > bytes.len() {
        return Err("Truncated shortcut string data".into());
    }
    let units: Vec<u16> = bytes[*offset..*offset + byte_len]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    *offset += byte_len;
    Ok(String::from_utf16_lossy(&units))
}

fn read_nul_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn write_atomic(path: &Path, bytes: &[u8], executable: bool) -> Result<(), String> {
    let parent = path.parent().ok_or("Shortcut path has no parent directory")?;
    fs::create_dir_all(parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("Could not stage {}: {e}", path.display()))?;
    temp.write_all(bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Could not set permissions on {}: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    temp.persist(path)
        .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(())
}

pub fn create_linux_shortcut(
    roots: &ShortcutRoots,
    request: &ShortcutRequest,
) -> Result<CreatedShortcuts, String> {
    let stem = sanitize_filename(&request.title);
    let file_name = format!("{stem}.desktop");
    let exec = desktop_exec_line(&request.exe, request.in_flatpak, &request.game_key);
    let icon = request
        .icon_path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    let text = desktop_entry_text(&request.title, &exec, icon.as_deref());

    let mut created = CreatedShortcuts {
        icon: request.icon_path.clone(),
        ..Default::default()
    };
    let menu_path = roots.applications.join(&file_name);
    write_atomic(&menu_path, text.as_bytes(), true)?;
    created.menu = Some(menu_path);

    if let Some(desktop_dir) = &roots.desktop {
        let desktop_path = desktop_dir.join(&file_name);
        write_atomic(&desktop_path, text.as_bytes(), true)?;
        created.desktop = Some(desktop_path);
    }
    Ok(created)
}

pub fn create_windows_shortcut(
    roots: &ShortcutRoots,
    request: &ShortcutRequest,
    icon_png: Option<&[u8]>,
    icon_dir: &Path,
) -> Result<CreatedShortcuts, String> {
    let mut request = request.clone();
    if let Some(png) = icon_png
        && let Some(ico) = ico_from_png(png)
    {
        let ico_path = icon_dir.join(format!("{}.ico", sanitize_key_stem(&request.game_key)));
        write_atomic(&ico_path, &ico, false)?;
        request.icon_path = Some(ico_path);
    }
    let bytes = encode_lnk(&windows_link(&request))?;
    let stem = sanitize_filename(&request.title);
    let file_name = format!("{stem}.lnk");

    let mut created = CreatedShortcuts {
        icon: request.icon_path.clone(),
        ..Default::default()
    };
    let menu_path = roots.applications.join(&file_name);
    write_atomic(&menu_path, &bytes, false)?;
    created.menu = Some(menu_path);

    if let Some(desktop_dir) = &roots.desktop {
        let desktop_path = desktop_dir.join(&file_name);
        write_atomic(&desktop_path, &bytes, false)?;
        created.desktop = Some(desktop_path);
    }
    Ok(created)
}

pub fn default_roots() -> Result<ShortcutRoots, String> {
    let home = platform::home().ok_or("Could not locate user home directory")?;
    if cfg!(windows) {
        let desktop = Some(home.join("Desktop")).filter(|p| p.is_dir());
        let appdata = env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));
        let applications = appdata
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        Ok(ShortcutRoots {
            desktop,
            applications,
        })
    } else {
        let desktop = linux_desktop_dir(&home).filter(|p| p.is_dir());
        let data = ferestre::host_dir(&home, "XDG_DATA_HOME", ".local/share");
        Ok(ShortcutRoots {
            desktop,
            applications: data.join("applications"),
        })
    }
}

pub fn linux_desktop_dir(home: &Path) -> Option<PathBuf> {
    let config = ferestre::host_dir(home, "XDG_CONFIG_HOME", ".config");
    let user_dirs = config.join("user-dirs.dirs");
    if let Ok(text) = fs::read_to_string(user_dirs)
        && let Some(dir) = parse_xdg_user_dir(&text, "XDG_DESKTOP_DIR", home)
    {
        return Some(dir);
    }
    Some(home.join("Desktop"))
}

fn parse_xdg_user_dir(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.trim().trim_matches('"');
        if let Some(rest) = value.strip_prefix("$HOME/") {
            return Some(home.join(rest));
        }
        if value == "$HOME" {
            return Some(home.to_path_buf());
        }
        let path = PathBuf::from(value);
        if path.is_absolute() {
            return Some(path);
        }
    }
    None
}

pub fn shortcut_icons_dir(data_dir: &Path) -> PathBuf {
    if cfg!(target_os = "linux")
        && in_flatpak()
        && let Some(home) = platform::home()
    {
        return ferestre::host_dir(&home, "XDG_DATA_HOME", ".local/share")
            .join(storage::APP_ID)
            .join("shortcut-icons");
    }
    data_dir.join("shortcut-icons")
}

pub fn create_game_shortcut(
    data_dir: &Path,
    game_key: &str,
    title: &str,
    icon_png: Option<&[u8]>,
) -> Result<CreatedShortcuts, String> {
    let roots = default_roots()?;
    let exe = own_exe()?;
    let flatpak = in_flatpak();
    let icon_dir = shortcut_icons_dir(data_dir);
    if cfg!(windows) {
        let request = ShortcutRequest {
            game_key: game_key.to_owned(),
            title: title.to_owned(),
            exe,
            in_flatpak: false,
            icon_path: None,
        };
        create_windows_shortcut(&roots, &request, icon_png, &icon_dir)
    } else {
        let icon_path = if let Some(png) = icon_png {
            let path = icon_dir.join(format!("{}.png", sanitize_key_stem(game_key)));
            write_atomic(&path, png, false)?;
            Some(path)
        } else {
            None
        };
        let request = ShortcutRequest {
            game_key: game_key.to_owned(),
            title: title.to_owned(),
            exe,
            in_flatpak: flatpak,
            icon_path,
        };
        create_linux_shortcut(&roots, &request)
    }
}

#[cfg(windows)]
pub fn register_url_protocol(exe: &Path) -> Result<(), String> {
    register_url_protocol_at(r"Software\Classes\raesir", exe)
}

#[cfg(windows)]
pub fn register_url_protocol_at(key: &str, exe: &Path) -> Result<(), String> {
    let exe_str = exe.display();
    let values = [
        (key.to_owned(), "", "URL:Raesir".to_owned()),
        (key.to_owned(), "URL Protocol", String::new()),
        (format!(r"{key}\DefaultIcon"), "", format!("\"{exe_str}\",0")),
        (
            format!(r"{key}\shell\open\command"),
            "",
            format!("\"{exe_str}\" \"%1\""),
        ),
    ];
    for (subkey, name, value) in values {
        if crate::autostart::read_hkcu_string(&subkey, name).as_deref() != Some(value.as_str()) {
            crate::autostart::write_hkcu_string(&subkey, name, &value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        png
    }

    #[test]
    fn launch_uri_round_trips_game_keys() {
        for key in ["steam:400", "epic:Sugar:App Name", "xbox:9P5786PJB9RP", "ea:a/b?c#d"] {
            let uri = launch_uri(key);
            assert!(uri.starts_with("raesir://launch/"), "{uri}");
            assert_eq!(parse_launch_uri(&uri).as_deref(), Some(key));
        }
        assert_eq!(
            parse_launch_uri("RAESIR://LAUNCH/steam%3A620/").as_deref(),
            Some("steam:620")
        );
        assert_eq!(parse_launch_uri("raesir://launch/"), None);
        assert_eq!(parse_launch_uri("steam://run/400"), None);
        assert_eq!(parse_launch_uri("raesir://launch/%ZZ"), None);
    }

    #[test]
    fn sanitize_filename_strips_forbidden_chars_and_reserved_names() {
        assert_eq!(sanitize_filename("Half-Life: Alyx"), "Half-Life Alyx");
        assert_eq!(sanitize_filename("A/B\\C*D?E\"F<G>H|I"), "A B C D E F G H I");
        assert_eq!(sanitize_filename("CON"), "CON_");
        assert_eq!(sanitize_filename("   ...  "), "Game");
    }

    #[test]
    fn desktop_exec_quoting_and_flatpak_exec_format() {
        assert_eq!(
            quote_desktop_exec_arg("/opt/My Apps/raesir"),
            "\"/opt/My Apps/raesir\""
        );
        assert_eq!(
            quote_desktop_exec_arg("raesir://launch/steam%3A400"),
            "raesir://launch/steam%%3A400"
        );
        assert_eq!(
            desktop_exec_line(Path::new("/usr/bin/raesir"), false, "steam:400"),
            "/usr/bin/raesir raesir://launch/steam%%3A400"
        );
        assert_eq!(
            desktop_exec_line(Path::new("/app/bin/raesir"), true, "steam:400"),
            "flatpak run com.chipichapa.raesir raesir://launch/steam%%3A400"
        );
    }

    #[test]
    fn creates_linux_desktop_shortcuts_with_game_icon() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ShortcutRoots {
            desktop: Some(dir.path().join("Desktop")),
            applications: dir.path().join("applications"),
        };
        let icon = dir.path().join("icons/steam_400.png");
        let request = ShortcutRequest {
            game_key: "steam:400".into(),
            title: "Portal: Still Alive".into(),
            exe: PathBuf::from("/opt/My Apps/raesir"),
            in_flatpak: false,
            icon_path: Some(icon.clone()),
        };
        let created = create_linux_shortcut(&roots, &request).unwrap();
        let desktop_file = created.desktop.unwrap();
        let menu_file = created.menu.unwrap();
        assert_eq!(desktop_file, dir.path().join("Desktop/Portal Still Alive.desktop"));
        assert_eq!(menu_file, dir.path().join("applications/Portal Still Alive.desktop"));
        for file in [&desktop_file, &menu_file] {
            let text = fs::read_to_string(file).unwrap();
            assert!(text.contains("[Desktop Entry]\n"));
            assert!(text.contains("Name=Portal: Still Alive\n"));
            assert!(text.contains("Exec=\"/opt/My Apps/raesir\" raesir://launch/steam%%3A400\n"));
            assert!(text.contains(&format!("Icon={}\n", icon.display())));
            assert!(text.contains("Categories=Game;\n"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o755);
            }
        }
    }

    #[test]
    fn ico_wraps_valid_png_and_rejects_invalid_inputs() {
        let png = sample_png(256, 256);
        let ico = ico_from_png(&png).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(&ico[6..14], &[0, 0, 0, 0, 1, 0, 32, 0]);
        assert_eq!(
            u32::from_le_bytes(ico[14..18].try_into().unwrap()) as usize,
            png.len()
        );
        assert_eq!(u32::from_le_bytes(ico[18..22].try_into().unwrap()), 22);
        assert_eq!(&ico[22..], &png[..]);

        assert!(ico_from_png(b"not a png").is_none());
        assert!(ico_from_png(&sample_png(512, 512)).is_none());
        assert!(ico_from_png(&sample_png(0, 64)).is_none());
    }

    #[test]
    fn creates_windows_lnk_shortcuts_with_generated_ico_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ShortcutRoots {
            desktop: Some(dir.path().join("Desktop")),
            applications: dir.path().join("StartMenu"),
        };
        let icon_dir = dir.path().join("shortcut-icons");
        let request = ShortcutRequest {
            game_key: "epic:MyGame".into(),
            title: "Cyber: Drift".into(),
            exe: PathBuf::from(r"C:\Users\Player\AppData\Local\Programs\Raesir\raesir.exe"),
            in_flatpak: false,
            icon_path: None,
        };
        let png = sample_png(256, 256);
        let created = create_windows_shortcut(&roots, &request, Some(&png), &icon_dir).unwrap();
        let ico_path = created.icon.unwrap();
        assert_eq!(ico_path, icon_dir.join("epic_MyGame.ico"));
        assert_eq!(&fs::read(&ico_path).unwrap()[..6], &[0, 0, 1, 0, 1, 0]);

        for file in [created.desktop.unwrap(), created.menu.unwrap()] {
            assert_eq!(file.file_name().unwrap(), "Cyber Drift.lnk");
            let bytes = fs::read(&file).unwrap();
            assert_eq!(&bytes[0..4], &LNK_HEADER_SIZE.to_le_bytes());
            assert_eq!(&bytes[4..20], &LNK_CLSID);
            let decoded = decode_lnk(&bytes).unwrap();
            assert_eq!(decoded.target, request.exe);
            assert_eq!(decoded.arguments, "raesir://launch/epic%3AMyGame");
            assert_eq!(decoded.description, "Cyber: Drift");
            assert_eq!(decoded.icon, Some((ico_path.clone(), 0)));
            assert_eq!(decoded.working_dir.as_deref(), request.exe.parent());
        }
    }

    #[test]
    fn parses_xdg_user_dirs_for_desktop_path() {
        let home = Path::new("/home/alice");
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\n";
        assert_eq!(
            parse_xdg_user_dir(text, "XDG_DESKTOP_DIR", home),
            Some(PathBuf::from("/home/alice/Escritorio"))
        );
        let abs = "XDG_DESKTOP_DIR=\"/mnt/data/Desktop\"\n";
        assert_eq!(
            parse_xdg_user_dir(abs, "XDG_DESKTOP_DIR", home),
            Some(PathBuf::from("/mnt/data/Desktop"))
        );
    }
}
