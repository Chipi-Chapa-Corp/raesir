//! `nxm://` (Nexus Mods) and `ror2mm://` (Thunderstore) URI parsing,
//! opt-in desktop handler registration, and single-instance routing.
use crate::model::LibraryGame;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NxmLink {
    pub domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub key: Option<String>,
    pub expires: Option<u64>,
    pub user_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ror2mmLink {
    pub namespace: String,
    pub name: String,
    pub version: Option<String>,
}

impl Ror2mmLink {
    pub fn package_id(&self) -> String {
        format!("{}-{}", self.namespace, self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModUri {
    Nxm(NxmLink),
    Ror2mm(Ror2mmLink),
}

pub fn is_mod_uri(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("nxm://"))
        || trimmed
            .get(..9)
            .is_some_and(|s| s.eq_ignore_ascii_case("ror2mm://"))
}

pub fn parse_mod_uri(raw: &str) -> Result<ModUri, String> {
    let trimmed = raw.trim();
    if trimmed
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("nxm://"))
    {
        parse_nxm(trimmed).map(ModUri::Nxm)
    } else if trimmed
        .get(..9)
        .is_some_and(|s| s.eq_ignore_ascii_case("ror2mm://"))
    {
        parse_ror2mm(trimmed).map(ModUri::Ror2mm)
    } else {
        Err("Unsupported mod link scheme".into())
    }
}

pub fn parse_nxm(url: &str) -> Result<NxmLink, String> {
    let trimmed = url.trim();
    let rest = trimmed
        .get(..6)
        .filter(|s| s.eq_ignore_ascii_case("nxm://"))
        .map(|_| &trimmed[6..])
        .ok_or("Not a Nexus Mods download link")?;
    let rest = rest.split('#').next().unwrap_or("");
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let domain = parts
        .first()
        .filter(|d| !d.is_empty())
        .map(|d| d.to_ascii_lowercase())
        .ok_or("Invalid Nexus Mods link")?;
    let kw = |idx: usize, expected: &str| {
        parts
            .get(idx)
            .is_some_and(|p| p.eq_ignore_ascii_case(expected))
    };
    if kw(1, "collections") && kw(3, "revisions") && parts.len() == 5 {
        return Err("Nexus Mods collections are not supported yet; install individual mods".into());
    }
    if !(parts.len() == 5 && kw(1, "mods") && kw(3, "files")) {
        return Err("Invalid Nexus Mods download link".into());
    }
    let mod_id = parts[2]
        .parse::<u64>()
        .map_err(|_| "Invalid Nexus mod ID")?;
    let file_id = parts[4]
        .parse::<u64>()
        .map_err(|_| "Invalid Nexus file ID")?;
    let mut link = NxmLink {
        domain,
        mod_id,
        file_id,
        key: None,
        expires: None,
        user_id: None,
    };
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let decoded = percent_decode(&v.replace('+', " "));
        match k.to_ascii_lowercase().as_str() {
            "key" if !decoded.is_empty() => link.key = Some(decoded),
            "expires" => link.expires = decoded.parse().ok(),
            "user_id" => link.user_id = decoded.parse().ok(),
            _ => {}
        }
    }
    Ok(link)
}

pub fn parse_ror2mm(url: &str) -> Result<Ror2mmLink, String> {
    const PREFIX: &str = "v1/install/thunderstore.io/";
    let trimmed = url.trim();
    let rest = trimmed
        .get(..9)
        .filter(|s| s.eq_ignore_ascii_case("ror2mm://"))
        .map(|_| &trimmed[9..])
        .ok_or("Not a Thunderstore install link")?;
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let rest = rest
        .get(..PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(PREFIX))
        .map(|_| &rest[PREFIX.len()..])
        .ok_or("Invalid Thunderstore install link")?;
    let parts: Vec<String> = rest
        .trim_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();
    let valid_word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let valid_version = |s: &str| {
        !s.is_empty()
            && s.split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    };
    match parts.as_slice() {
        [ns, name] if valid_word(ns) && valid_word(name) => Ok(Ror2mmLink {
            namespace: ns.clone(),
            name: name.clone(),
            version: None,
        }),
        [ns, name, version] if valid_word(ns) && valid_word(name) && valid_version(version) => {
            Ok(Ror2mmLink {
                namespace: ns.clone(),
                name: name.clone(),
                version: Some(version.clone()),
            })
        }
        _ => Err("Invalid Thunderstore install link".into()),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Finds the best local game in `catalog` matching a Nexus Mods game domain.
pub fn match_nxm_game<'a>(catalog: &'a [LibraryGame], domain: &str) -> Option<&'a LibraryGame> {
    let mut fallback = None;
    for game in catalog {
        let matched = super::recipes::for_game(game)
            .is_some_and(|r| r.nexus_domain.eq_ignore_ascii_case(domain))
            || super::modde::registration(game)
                .and_then(|reg| reg.nexus_domain)
                .is_some_and(|d| d.eq_ignore_ascii_case(domain));
        if matched {
            if crate::catalog::local(&game.installations) {
                return Some(game);
            }
            if fallback.is_none() {
                fallback = Some(game);
            }
        }
    }
    fallback
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandlerStatus {
    Registered,
    Other,
    Unset,
}

const DESKTOP_FILE: &str = "com.chipichapa.raesir-mods.desktop";
const FLATPAK_DESKTOP_FILE: &str = "com.chipichapa.raesir.desktop";
const MIME_SCHEMES: [&str; 2] = ["x-scheme-handler/nxm", "x-scheme-handler/ror2mm"];

fn running_in_flatpak() -> bool {
    Path::new("/.flatpak-info").is_file()
}

pub fn desktop_entry_contents(exe: &Path) -> String {
    desktop_entry_contents_for_env(exe, running_in_flatpak())
}

pub fn desktop_entry_contents_for_env(exe: &Path, is_flatpak: bool) -> String {
    let exec_line = if is_flatpak {
        format!("flatpak run {} %u", crate::storage::APP_ID)
    } else {
        format!("{} %u", quote_desktop_exec(&exe.to_string_lossy()))
    };
    format!(
        "[Desktop Entry]\nType=Application\nName=Raesir (Mods)\nComment=Handle Nexus Mods (nxm://) and Thunderstore (ror2mm://) links\nExec={exec_line}\nIcon={}\nTerminal=false\nNoDisplay=true\nMimeType=x-scheme-handler/nxm;x-scheme-handler/ror2mm;\n",
        crate::storage::APP_ID
    )
}

fn quote_desktop_exec(arg: &str) -> String {
    if arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | '$' | '`' | '%'))
    {
        let mut out = String::from("\"");
        for ch in arg.chars() {
            if matches!(ch, '"' | '\\' | '$' | '`') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        arg.to_owned()
    }
}

pub fn parse_xdg_mime_output(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

pub fn status_from_handlers(handlers: &[Option<String>]) -> HandlerStatus {
    let ours = |h: &Option<String>| {
        matches!(h.as_deref(), Some(DESKTOP_FILE) | Some(FLATPAK_DESKTOP_FILE))
    };
    if !handlers.is_empty() && handlers.iter().all(ours) {
        HandlerStatus::Registered
    } else if handlers.iter().any(|h| h.is_some() && !ours(h)) {
        HandlerStatus::Other
    } else {
        HandlerStatus::Unset
    }
}

pub fn read_mimeapps_default(text: &str, scheme: &str) -> Option<String> {
    let mut in_default = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_default = line == "[Default Applications]";
            continue;
        }
        if !in_default {
            continue;
        }
        if let Some((lhs, rhs)) = line.split_once('=')
            && lhs.trim() == scheme
        {
            return rhs
                .split(';')
                .map(str::trim)
                .find(|entry| !entry.is_empty())
                .map(str::to_owned);
        }
    }
    None
}

pub fn set_in_mimeapps(text: &str, desktop_file: &str) -> String {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut current_header = String::new();
    let mut current_lines: Vec<String> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if !current_header.is_empty() || !current_lines.is_empty() {
                sections.push((current_header, current_lines));
            }
            current_header = trimmed.to_owned();
            current_lines = Vec::new();
        } else {
            current_lines.push(line.to_owned());
        }
    }
    if !current_header.is_empty() || !current_lines.is_empty() {
        sections.push((current_header, current_lines));
    }

    let mut found_default = false;
    for (header, lines) in &mut sections {
        if header == "[Default Applications]" {
            found_default = true;
            for scheme in MIME_SCHEMES {
                let entry = format!("{scheme}={desktop_file}");
                if let Some(slot) = lines.iter_mut().find(|l| {
                    l.split_once('=')
                        .is_some_and(|(lhs, _)| lhs.trim() == scheme)
                }) {
                    *slot = entry;
                } else {
                    lines.push(entry);
                }
            }
        }
    }

    if !found_default {
        sections.push((
            "[Default Applications]".into(),
            MIME_SCHEMES
                .iter()
                .map(|scheme| format!("{scheme}={desktop_file}"))
                .collect(),
        ));
    }

    let mut out = String::new();
    for (idx, (header, lines)) in sections.into_iter().enumerate() {
        if idx > 0 && !out.ends_with("\n\n") && !out.is_empty() {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push('\n');
        }
        if !header.is_empty() {
            out.push_str(&header);
            out.push('\n');
        }
        for line in lines {
            if line.is_empty() && header.is_empty() {
                continue;
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn refresh_desktop_database(applications: &Path) {
    use std::process::{Command, Stdio};
    let mut cmd = if running_in_flatpak() {
        let mut c = Command::new("flatpak-spawn");
        c.args(["--host", "update-desktop-database"]);
        c
    } else {
        Command::new("update-desktop-database")
    };
    let _ = cmd
        .arg(applications)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub fn handler_status() -> HandlerStatus {
    #[cfg(target_os = "linux")]
    {
        if let Some(config) = xdg_config_dir() {
            let mimeapps = config.join("mimeapps.list");
            if let Ok(text) = fs::read_to_string(&mimeapps) {
                let handlers: Vec<Option<String>> = MIME_SCHEMES
                    .iter()
                    .map(|scheme| read_mimeapps_default(&text, scheme))
                    .collect();
                let status = status_from_handlers(&handlers);
                if status != HandlerStatus::Unset {
                    return status;
                }
            }
        }
        use std::process::{Command, Stdio};
        let handlers: Vec<Option<String>> = MIME_SCHEMES
            .iter()
            .map(|scheme| {
                let output = Command::new("xdg-mime")
                    .args(["query", "default", scheme])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                parse_xdg_mime_output(&String::from_utf8_lossy(&output.stdout))
            })
            .collect();
        status_from_handlers(&handlers)
    }
    #[cfg(not(target_os = "linux"))]
    {
        HandlerStatus::Unset
    }
}

pub fn register_handlers(exe: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let applications = xdg_applications_dir()?;
        write_desktop_entry(&applications, exe)?;
        let config = xdg_config_dir().ok_or("Could not find config directory")?;
        fs::create_dir_all(&config)
            .map_err(|e| format!("Could not create {}: {e}", config.display()))?;
        let mimeapps = config.join("mimeapps.list");
        let existing = fs::read_to_string(&mimeapps).unwrap_or_default();
        let updated = set_in_mimeapps(&existing, DESKTOP_FILE);
        fs::write(&mimeapps, updated)
            .map_err(|e| format!("Could not update {}: {e}", mimeapps.display()))?;
        refresh_desktop_database(&applications);
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = exe;
        Err("Desktop URI registration is not supported on this platform yet".into())
    }
}

pub fn unregister_handlers() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let applications = xdg_applications_dir()?;
        let desktop_path = applications.join(DESKTOP_FILE);
        if desktop_path.exists() {
            fs::remove_file(&desktop_path).map_err(|e| {
                format!(
                    "Could not remove desktop entry {}: {e}",
                    desktop_path.display()
                )
            })?;
        }
        if let Some(config) = xdg_config_dir() {
            let mimeapps = config.join("mimeapps.list");
            if let Ok(text) = fs::read_to_string(&mimeapps) {
                let cleaned = remove_from_mimeapps(&text, DESKTOP_FILE);
                let cleaned = remove_from_mimeapps(&cleaned, FLATPAK_DESKTOP_FILE);
                if cleaned != text {
                    let _ = fs::write(&mimeapps, cleaned);
                }
            }
        }
        refresh_desktop_database(&applications);
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn xdg_applications_dir() -> Result<PathBuf, String> {
    if !running_in_flatpak()
        && let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty())
    {
        return Ok(PathBuf::from(dir).join("applications"));
    }
    let home = crate::platform::home().ok_or("Could not find home directory")?;
    Ok(home.join(".local/share/applications"))
}

#[cfg(target_os = "linux")]
fn xdg_config_dir() -> Option<PathBuf> {
    if !running_in_flatpak()
        && let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty())
    {
        return Some(PathBuf::from(dir));
    }
    crate::platform::home().map(|h| h.join(".config"))
}

pub fn write_desktop_entry(applications: &Path, exe: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(applications)
        .map_err(|e| format!("Could not create {}: {e}", applications.display()))?;
    let file = applications.join(DESKTOP_FILE);
    fs::write(&file, desktop_entry_contents(exe))
        .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
    Ok(file)
}

pub fn remove_from_mimeapps(text: &str, desktop_file: &str) -> String {
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some((lhs, rhs)) = line.split_once('=')
            && MIME_SCHEMES.contains(&lhs.trim())
        {
            let kept: Vec<&str> = rhs
                .split(';')
                .map(str::trim)
                .filter(|item| !item.is_empty() && *item != desktop_file)
                .collect();
            if !kept.is_empty() {
                out.push(format!("{}={};", lhs.trim(), kept.join(";")));
            }
            continue;
        }
        out.push(line.to_owned());
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') && !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// Drops a pending URI file into `<cache>/uri-inbox/` for a running instance to
/// pick up, or returns `Ok(path)` to be read on startup.
pub fn enqueue_uri(cache_dir: &Path, uri: &str) -> Result<PathBuf, String> {
    let inbox = cache_dir.join("uri-inbox");
    fs::create_dir_all(&inbox).map_err(|e| e.to_string())?;
    let id = uuid::Uuid::new_v4();
    let path = inbox.join(format!("{id}.uri"));
    let temp = tempfile::NamedTempFile::new_in(&inbox).map_err(|e| e.to_string())?;
    fs::write(temp.path(), uri.as_bytes()).map_err(|e| e.to_string())?;
    temp.persist(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Reads and deletes all queued mod URIs from `<cache>/uri-inbox/`.
pub fn drain_uris(cache_dir: &Path) -> Vec<String> {
    let inbox = cache_dir.join("uri-inbox");
    let Ok(entries) = fs::read_dir(&inbox) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("uri"))
        .collect();
    paths.sort();
    let mut uris = Vec::new();
    for path in paths {
        if let Ok(raw) = fs::read_to_string(&path) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                uris.push(trimmed.to_owned());
            }
        }
        let _ = fs::remove_file(path);
    }
    uris
}

/// Checks whether a running Raesir instance holds the live instance lock.
pub fn running_instance_present(cache_dir: &Path) -> bool {
    let lock_path = cache_dir.join("instance.lock");
    let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(&lock_path) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(_) => true,
    }
}

/// Holds the single-instance lock for the lifetime of the GUI process.
pub fn acquire_instance_lock(cache_dir: &Path) -> Option<fs::File> {
    fs::create_dir_all(cache_dir).ok()?;
    let lock_path = cache_dir.join("instance.lock");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nxm_and_ror2mm_links_and_rejects_invalid_ones() {
        assert_eq!(
            parse_mod_uri(
                "nxm://SkyrimSpecialEdition/mods/12604/files/35407?key=a%2Bb%3D&expires=1790000000&user_id=42"
            ),
            Ok(ModUri::Nxm(NxmLink {
                domain: "skyrimspecialedition".into(),
                mod_id: 12604,
                file_id: 35407,
                key: Some("a+b=".into()),
                expires: Some(1_790_000_000),
                user_id: Some(42),
            }))
        );
        assert_eq!(
            parse_mod_uri("ror2mm://v1/install/thunderstore.io/BepInEx/BepInExPack/5.4.2100/"),
            Ok(ModUri::Ror2mm(Ror2mmLink {
                namespace: "BepInEx".into(),
                name: "BepInExPack".into(),
                version: Some("5.4.2100".into()),
            }))
        );
        assert_eq!(
            parse_ror2mm("ROR2MM://v1/install/thunderstore.io/Owner/Mod").unwrap().package_id(),
            "Owner-Mod"
        );
        assert!(parse_nxm("nxm://skyrimspecialedition/collections/abc/revisions/1").is_err());
        assert!(parse_mod_uri("https://example.com").is_err());
        assert!(parse_ror2mm("ror2mm://v1/install/other.site/a/b/1.0.0/").is_err());
        assert!(is_mod_uri("NXM://skyrimspecialedition/mods/1/files/2"));
        assert!(is_mod_uri("ror2mm://v1/install/thunderstore.io/a/b"));
        assert!(!is_mod_uri("steam://run/489830"));
    }

    #[test]
    fn desktop_entry_and_mimeapps_cleanup_work() {
        let dir = tempfile::tempdir().unwrap();
        let entry = write_desktop_entry(dir.path(), Path::new("/opt/My Apps/raesir")).unwrap();
        let contents = fs::read_to_string(entry).unwrap();
        assert!(contents.contains("Exec=\"/opt/My Apps/raesir\" %u\n"));
        assert!(contents.contains("MimeType=x-scheme-handler/nxm;x-scheme-handler/ror2mm;\n"));

        assert_eq!(
            status_from_handlers(&[Some(DESKTOP_FILE.into()), Some(DESKTOP_FILE.into())]),
            HandlerStatus::Registered
        );
        assert_eq!(
            status_from_handlers(&[Some(DESKTOP_FILE.into()), Some("vortex.desktop".into())]),
            HandlerStatus::Other
        );
        assert_eq!(status_from_handlers(&[None, None]), HandlerStatus::Unset);

        let mimeapps = "[Default Applications]\nx-scheme-handler/nxm=com.chipichapa.raesir-mods.desktop;\nx-scheme-handler/ror2mm=other.desktop;com.chipichapa.raesir-mods.desktop;\n";
        let cleaned = remove_from_mimeapps(mimeapps, DESKTOP_FILE);
        assert!(!cleaned.contains(DESKTOP_FILE));
        assert!(cleaned.contains("x-scheme-handler/ror2mm=other.desktop;"));

        let added = set_in_mimeapps("[Added Associations]\ntext/plain=org.gnome.TextEditor.desktop\n", DESKTOP_FILE);
        assert_eq!(
            read_mimeapps_default(&added, "x-scheme-handler/nxm").as_deref(),
            Some(DESKTOP_FILE)
        );
        assert_eq!(
            read_mimeapps_default(&added, "x-scheme-handler/ror2mm").as_deref(),
            Some(DESKTOP_FILE)
        );
        assert!(added.contains("text/plain=org.gnome.TextEditor.desktop"));

        let flatpak_desktop = desktop_entry_contents_for_env(Path::new("/app/bin/raesir"), true);
        assert!(flatpak_desktop.contains("Exec=flatpak run com.chipichapa.raesir %u\n"));
    }

    #[test]
    fn uri_inbox_enqueue_and_drain_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        enqueue_uri(dir.path(), "nxm://skyrimspecialedition/mods/1/files/2").unwrap();
        enqueue_uri(dir.path(), "ror2mm://v1/install/thunderstore.io/A/B/1.0.0/").unwrap();
        let drained = drain_uris(dir.path());
        assert_eq!(drained.len(), 2);
        assert!(drain_uris(dir.path()).is_empty());
    }
}
