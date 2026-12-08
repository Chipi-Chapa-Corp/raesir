use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::NoPadding};
use base64::Engine;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Emulator {
    RetroArch,
    DuckStation,
    Pcsx2,
    Ppsspp,
    Dolphin,
    Flycast,
}

impl Emulator {
    pub const ALL: [Self; 6] = [
        Self::RetroArch,
        Self::DuckStation,
        Self::Pcsx2,
        Self::Ppsspp,
        Self::Dolphin,
        Self::Flycast,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::RetroArch => "RetroArch",
            Self::DuckStation => "DuckStation",
            Self::Pcsx2 => "PCSX2",
            Self::Ppsspp => "PPSSPP",
            Self::Dolphin => "Dolphin",
            Self::Flycast => "Flycast",
        }
    }

    const fn flatpak_id(self) -> &'static str {
        match self {
            Self::RetroArch => "org.libretro.RetroArch",
            Self::DuckStation => "org.duckstation.DuckStation",
            Self::Pcsx2 => "net.pcsx2.PCSX2",
            Self::Ppsspp => "org.ppsspp.PPSSPP",
            Self::Dolphin => "org.DolphinEmu.dolphin-emu",
            Self::Flycast => "org.flycast.Flycast",
        }
    }

    const fn process_names(self) -> &'static [&'static str] {
        match self {
            Self::RetroArch => &["retroarch"],
            Self::DuckStation => &["duckstation-qt", "duckstation-nogui", "duckstation"],
            Self::Pcsx2 => &["pcsx2-qt", "pcsx2"],
            Self::Ppsspp => &["ppssppqt", "ppssppsdl", "ppssppwindows64", "ppsspp"],
            Self::Dolphin => &["dolphin-emu", "dolphin-emu-nogui", "dolphin"],
            Self::Flycast => &["flycast"],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncState {
    SignedIn,
    SignedOut,
    NotSetUp,
    Running,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmulatorSyncStatus {
    pub emulator: Emulator,
    pub config: Option<PathBuf>,
    pub state: SyncState,
}

pub struct EmulatorLogin<'a> {
    pub username: &'a str,
    pub token: &'a str,
    pub hardcore: bool,
}

#[derive(Clone, Copy)]
enum Bools {
    Lower,
    Title,
    YesNo,
}

impl Bools {
    fn word(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Lower, true) => "true",
            (Self::Lower, false) => "false",
            (Self::Title, true) => "True",
            (Self::Title, false) => "False",
            (Self::YesNo, true) => "yes",
            (Self::YesNo, false) => "no",
        }
    }
}

#[derive(Clone, Copy)]
enum TokenMode {
    Plain(&'static str),
    Encrypted(&'static str),
    SideFile(&'static str),
    Secrets(&'static str),
}

struct Spec {
    section: &'static str,
    enabled: &'static str,
    hardcore: &'static str,
    username: &'static str,
    token: TokenMode,
    timestamp: Option<&'static str>,
    blank: &'static [&'static str],
    bools: Bools,
    quote: bool,
}

fn spec(emulator: Emulator) -> Spec {
    match emulator {
        Emulator::RetroArch => Spec {
            section: "",
            enabled: "cheevos_enable",
            hardcore: "cheevos_hardcore_mode_enable",
            username: "cheevos_username",
            token: TokenMode::Plain("cheevos_token"),
            timestamp: None,
            blank: &["cheevos_password"],
            bools: Bools::Lower,
            quote: true,
        },
        Emulator::DuckStation => Spec {
            section: "Cheevos",
            enabled: "Enabled",
            hardcore: "ChallengeMode",
            username: "Username",
            token: TokenMode::Encrypted("Token"),
            timestamp: Some("LoginTimestamp"),
            blank: &[],
            bools: Bools::Lower,
            quote: false,
        },
        Emulator::Pcsx2 => Spec {
            section: "Achievements",
            enabled: "Enabled",
            hardcore: "ChallengeMode",
            username: "Username",
            token: TokenMode::Secrets("Token"),
            timestamp: Some("LoginTimestamp"),
            blank: &[],
            bools: Bools::Lower,
            quote: false,
        },
        Emulator::Ppsspp => Spec {
            section: "Achievements",
            enabled: "AchievementsEnable",
            hardcore: "AchievementsChallengeMode",
            username: "AchievementsUserName",
            token: TokenMode::SideFile("ppsspp_retroachievements.dat"),
            timestamp: None,
            blank: &[],
            bools: Bools::Title,
            quote: false,
        },
        Emulator::Dolphin => Spec {
            section: "Achievements",
            enabled: "Enabled",
            hardcore: "HardcoreEnabled",
            username: "Username",
            token: TokenMode::Plain("ApiToken"),
            timestamp: None,
            blank: &[],
            bools: Bools::Title,
            quote: false,
        },
        Emulator::Flycast => Spec {
            section: "achievements",
            enabled: "Enabled",
            hardcore: "HardcoreMode",
            username: "UserName",
            token: TokenMode::Plain("Token"),
            timestamp: None,
            blank: &[],
            bools: Bools::YesNo,
            quote: false,
        },
    }
}

pub fn machine_key() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        fs::read_to_string("/etc/machine-id")
            .ok()
            .filter(|s| !s.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn duckstation_key_and_iv(machine: &str, username: &str) -> ([u8; 16], [u8; 16]) {
    let mut hasher = Sha256::new();
    hasher.update(machine.as_bytes());
    hasher.update(username.as_bytes());
    let mut digest = hasher.finalize();
    for _ in 0..100 {
        digest = Sha256::digest(digest);
    }
    let mut key = [0u8; 16];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&digest[..16]);
    iv.copy_from_slice(&digest[16..]);
    (key, iv)
}

pub fn encrypt_duckstation_token(token: &str, username: &str, machine: &str) -> String {
    let (key, iv) = duckstation_key_and_iv(machine, username);
    let mut data = token.as_bytes().to_vec();
    let padded_len = data.len().max(1).div_ceil(16) * 16;
    data.resize(padded_len, 0);
    let encrypted = Aes128CbcEnc::new(&key.into(), &iv.into())
        .encrypt_padded_mut::<NoPadding>(&mut data, padded_len)
        .expect("block-aligned buffer")
        .to_vec();
    base64::engine::general_purpose::STANDARD.encode(encrypted)
}

pub fn decrypt_duckstation_token(encrypted: &str, username: &str, machine: &str) -> Option<String> {
    let mut data = base64::engine::general_purpose::STANDARD
        .decode(encrypted.trim())
        .ok()?;
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let (key, iv) = duckstation_key_and_iv(machine, username);
    let plain = Aes128CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_mut::<NoPadding>(&mut data)
        .ok()?;
    let end = plain.iter().position(|b| *b == 0).unwrap_or(plain.len());
    String::from_utf8(plain[..end].to_vec()).ok()
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    text: String,
    eol: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ini {
    lines: Vec<Line>,
    eol: String,
}

enum LineKind<'a> {
    Section(&'a str),
    Entry(&'a str),
    Other,
}

fn classify(text: &str) -> LineKind<'_> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
        return LineKind::Other;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        return match rest.find(']') {
            Some(end) => LineKind::Section(&rest[..end]),
            None => LineKind::Other,
        };
    }
    match trimmed.split_once('=') {
        Some((k, _)) => LineKind::Entry(k.trim()),
        None => LineKind::Other,
    }
}

fn value_of(text: &str) -> &str {
    let value = text.split_once('=').map_or("", |(_, v)| v).trim();
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
}

fn replace_value(line: &str, value: &str) -> String {
    let eq = line.find('=').unwrap_or(line.len().saturating_sub(1));
    let after = &line[eq + 1..];
    let spaces = after.len() - after.trim_start().len();
    format!("{}{}", &line[..eq + 1 + spaces], value)
}

impl Ini {
    pub fn parse(text: &str) -> Self {
        let mut lines = Vec::new();
        let mut eol = None;
        let mut rest = text;
        while !rest.is_empty() {
            let (body, tail) = match rest.find('\n') {
                Some(at) => (&rest[..at], &rest[at + 1..]),
                None => (rest, ""),
            };
            let had_nl = body.len() + 1 + tail.len() == rest.len();
            let (line_text, line_eol) = match (had_nl, body.strip_suffix('\r')) {
                (true, Some(t)) => (t, "\r\n"),
                (true, None) => (body, "\n"),
                (false, _) => (body, ""),
            };
            if eol.is_none() && !line_eol.is_empty() {
                eol = Some(line_eol.to_owned());
            }
            lines.push(Line {
                text: line_text.to_owned(),
                eol: line_eol.to_owned(),
            });
            rest = tail;
        }
        Self {
            lines,
            eol: eol.unwrap_or_else(|| "\n".to_owned()),
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&line.text);
            out.push_str(&line.eol);
        }
        out
    }

    fn range(&self, section: &str) -> Option<std::ops::Range<usize>> {
        if section.is_empty() {
            let end = self
                .lines
                .iter()
                .position(|l| matches!(classify(&l.text), LineKind::Section(_)));
            return Some(0..end.unwrap_or(self.lines.len()));
        }
        let start = self
            .lines
            .iter()
            .position(|l| matches!(classify(&l.text), LineKind::Section(s) if s == section))?
            + 1;
        let len = self.lines[start..]
            .iter()
            .position(|l| matches!(classify(&l.text), LineKind::Section(_)))
            .unwrap_or(self.lines.len() - start);
        Some(start..start + len)
    }

    pub fn get(&self, section: &str, key: &str) -> Option<String> {
        let range = self.range(section)?;
        self.lines[range]
            .iter()
            .rev()
            .find(|l| matches!(classify(&l.text), LineKind::Entry(k) if k == key))
            .map(|l| value_of(&l.text).to_owned())
    }

    pub fn get_bool(&self, section: &str, key: &str) -> Option<bool> {
        match self.get(section, key)?.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" | "on" => Some(true),
            "false" | "no" | "0" | "off" => Some(false),
            _ => None,
        }
    }

    pub fn set(&mut self, section: &str, key: &str, value: &str, quote: bool) {
        let formatted = if quote {
            format!("\"{value}\"")
        } else {
            value.to_owned()
        };
        let Some(range) = self.range(section) else {
            if !self.lines.last().is_none_or(|l| l.text.trim().is_empty()) {
                self.insert(self.lines.len(), String::new());
            }
            self.insert(self.lines.len(), format!("[{section}]"));
            return self.set(section, key, &formatted, false);
        };
        let mut found = false;
        for line in &mut self.lines[range.clone()] {
            if matches!(classify(&line.text), LineKind::Entry(k) if k == key) {
                line.text = replace_value(&line.text, &formatted);
                found = true;
            }
        }
        if found {
            return;
        }
        let slice = &self.lines[range.clone()];
        let at = slice
            .iter()
            .rposition(|l| matches!(classify(&l.text), LineKind::Entry(_)))
            .map(|i| range.start + i + 1)
            .unwrap_or_else(|| {
                if section.is_empty() {
                    slice
                        .iter()
                        .rposition(|l| !l.text.trim().is_empty())
                        .map(|i| range.start + i + 1)
                        .unwrap_or(range.start)
                } else {
                    range.start
                }
            });
        self.insert(at, format!("{key} = {formatted}"));
    }

    fn insert(&mut self, at: usize, text: String) {
        if at > 0 && self.lines[at - 1].eol.is_empty() {
            self.lines[at - 1].eol = self.eol.clone();
        }
        self.lines.insert(
            at,
            Line {
                text,
                eol: self.eol.clone(),
            },
        );
    }
}

fn write_config_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = real
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(&real) {
        let _ = fs::set_permissions(tmp.path(), meta.permissions());
    } else {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600));
    }
    tmp.persist(&real)
        .map(|_| ())
        .map_err(|e| format!("Could not update {}: {}", path.display(), e.error))
}

fn set_existing(ini: &mut Ini, section: &str, key: &str, value: &str, quote: bool) {
    if ini.get(section, key).is_some() {
        ini.set(section, key, value, quote);
    }
}

fn apply_sign_in_file(
    spec: &Spec,
    config: &Path,
    login: &EmulatorLogin<'_>,
    now: u64,
    machine_fn: &dyn Fn() -> Option<String>,
) -> Result<(), String> {
    let text = fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let mut ini = Ini::parse(&text);
    let (s, q) = (spec.section, spec.quote);
    ini.set(s, spec.enabled, spec.bools.word(true), q);
    ini.set(s, spec.hardcore, spec.bools.word(login.hardcore), q);
    ini.set(s, spec.username, login.username, q);
    if let Some(ts) = spec.timestamp {
        ini.set(s, ts, &now.to_string(), q);
    }
    for key in spec.blank {
        set_existing(&mut ini, s, key, "", q);
    }
    match spec.token {
        TokenMode::Plain(key) => ini.set(s, key, login.token, q),
        TokenMode::Encrypted(key) => {
            let machine = machine_fn()
                .ok_or_else(|| "Machine ID is unavailable to encrypt DuckStation token".to_owned())?;
            ini.set(
                s,
                key,
                &encrypt_duckstation_token(login.token, login.username, &machine),
                q,
            );
        }
        TokenMode::SideFile(name) => {
            write_config_bytes(&config.with_file_name(name), login.token.as_bytes())?;
        }
        TokenMode::Secrets(key) => {
            let secrets = config.with_file_name("secrets.ini");
            if secrets.is_file() {
                let sec_text = fs::read_to_string(&secrets)
                    .map_err(|e| format!("{}: {e}", secrets.display()))?;
                let mut sec = Ini::parse(&sec_text);
                sec.set(s, key, login.token, q);
                write_config_bytes(&secrets, sec.render().as_bytes())?;
                set_existing(&mut ini, s, key, "", q);
            } else {
                ini.set(s, key, login.token, q);
            }
        }
    }
    write_config_bytes(config, ini.render().as_bytes())
}

fn file_holds_user(
    spec: &Spec,
    config: &Path,
    username: &str,
    machine_fn: &dyn Fn() -> Option<String>,
) -> Result<bool, String> {
    let text = fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let ini = Ini::parse(&text);
    let s = spec.section;
    let user = ini.get(s, spec.username).unwrap_or_default();
    if user.is_empty()
        || !user.eq_ignore_ascii_case(username)
        || ini.get_bool(s, spec.enabled) != Some(true)
    {
        return Ok(false);
    }
    let token = match spec.token {
        TokenMode::Plain(key) => ini.get(s, key).unwrap_or_default(),
        TokenMode::Encrypted(key) => {
            let stored = ini.get(s, key).unwrap_or_default();
            machine_fn()
                .and_then(|m| decrypt_duckstation_token(&stored, &user, &m))
                .unwrap_or_default()
        }
        TokenMode::SideFile(name) => fs::read_to_string(config.with_file_name(name)).unwrap_or_default(),
        TokenMode::Secrets(key) => {
            let secrets = config.with_file_name("secrets.ini");
            let in_secrets = secrets
                .is_file()
                .then(|| fs::read_to_string(&secrets).ok())
                .flatten()
                .and_then(|t| Ini::parse(&t).get(s, key))
                .filter(|t| !t.is_empty());
            in_secrets.or_else(|| ini.get(s, key)).unwrap_or_default()
        }
    };
    Ok(!token.trim().is_empty())
}

fn apply_sign_out_file(spec: &Spec, config: &Path) -> Result<(), String> {
    let original = fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let mut ini = Ini::parse(&original);
    let (s, q) = (spec.section, spec.quote);
    set_existing(&mut ini, s, spec.enabled, spec.bools.word(false), q);
    set_existing(&mut ini, s, spec.username, "", q);
    for key in spec.timestamp.iter().chain(spec.blank) {
        set_existing(&mut ini, s, key, "", q);
    }
    match spec.token {
        TokenMode::Plain(key) | TokenMode::Encrypted(key) => set_existing(&mut ini, s, key, "", q),
        TokenMode::SideFile(name) => {
            let side = config.with_file_name(name);
            if let Err(e) = fs::remove_file(&side)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("{}: {e}", side.display()));
            }
        }
        TokenMode::Secrets(key) => {
            set_existing(&mut ini, s, key, "", q);
            let secrets = config.with_file_name("secrets.ini");
            if secrets.is_file() {
                let sec_text = fs::read_to_string(&secrets)
                    .map_err(|e| format!("{}: {e}", secrets.display()))?;
                let mut sec = Ini::parse(&sec_text);
                if sec.get(s, key).is_some_and(|v| !v.is_empty()) {
                    sec.set(s, key, "", q);
                    write_config_bytes(&secrets, sec.render().as_bytes())?;
                }
            }
        }
    }
    let rendered = ini.render();
    if rendered != original {
        write_config_bytes(config, rendered.as_bytes())?;
    }
    Ok(())
}

pub fn config_candidates(home: &Path, emulator: Emulator) -> Vec<PathBuf> {
    if cfg!(windows) {
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"));
        let docs = home.join("Documents");
        return match emulator {
            Emulator::RetroArch => vec![appdata.join("RetroArch/retroarch.cfg")],
            Emulator::DuckStation => vec![docs.join("DuckStation/settings.ini")],
            Emulator::Pcsx2 => vec![docs.join("PCSX2/inis/PCSX2.ini")],
            Emulator::Ppsspp => vec![docs.join("PPSSPP/PSP/SYSTEM/ppsspp.ini")],
            Emulator::Dolphin => vec![
                appdata.join("Dolphin Emulator/Config/RetroAchievements.ini"),
                docs.join("Dolphin Emulator/Config/RetroAchievements.ini"),
            ],
            Emulator::Flycast => vec![appdata.join("Flycast/emu.cfg")],
        };
    }

    let under = |cfg: PathBuf| -> PathBuf {
        match emulator {
            Emulator::RetroArch => cfg.join("retroarch/retroarch.cfg"),
            Emulator::DuckStation => cfg.join("duckstation/settings.ini"),
            Emulator::Pcsx2 => cfg.join("PCSX2/inis/PCSX2.ini"),
            Emulator::Ppsspp => cfg.join("ppsspp/PSP/SYSTEM/ppsspp.ini"),
            Emulator::Dolphin => cfg.join("dolphin-emu/RetroAchievements.ini"),
            Emulator::Flycast => cfg.join("flycast/emu.cfg"),
        }
    };
    let mut paths = Vec::new();
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute() && d.starts_with(home));
    match emulator {
        Emulator::DuckStation => {
            if let Some(xdg) = xdg {
                paths.push(under(xdg));
            }
            paths.push(home.join(".local/share/duckstation/settings.ini"));
            paths.push(home.join(".config/duckstation/settings.ini"));
        }
        Emulator::Dolphin => {
            paths.push(home.join(".dolphin-emu/Config/RetroAchievements.ini"));
            if let Some(xdg) = xdg {
                paths.push(under(xdg));
            }
            paths.push(under(home.join(".config")));
        }
        _ => {
            if let Some(xdg) = xdg {
                paths.push(under(xdg));
            }
            paths.push(under(home.join(".config")));
            if emulator == Emulator::RetroArch {
                paths.push(home.join(".retroarch.cfg"));
            }
        }
    }
    paths.push(under(
        home.join(".var/app")
            .join(emulator.flatpak_id())
            .join("config"),
    ));
    paths
}

fn running_emulators() -> HashSet<Emulator> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let mut active = HashSet::new();
    for proc in sys.processes().values() {
        let name = proc
            .name()
            .to_string_lossy()
            .to_ascii_lowercase();
        let stem = name.strip_suffix(".exe").unwrap_or(&name);
        for emu in Emulator::ALL {
            if emu.process_names().contains(&stem) {
                active.insert(emu);
            }
        }
    }
    active
}

pub fn sync_login(login: &EmulatorLogin<'_>) -> Vec<EmulatorSyncStatus> {
    let Some(home) = crate::platform::home() else {
        return Vec::new();
    };
    let running = running_emulators();
    sync_in_home(
        &home,
        Some(login),
        None,
        &|emu| running.contains(&emu),
        crate::util::unix_now(),
        &machine_key,
    )
}

pub fn sync_sign_out(username: &str) -> Vec<EmulatorSyncStatus> {
    let Some(home) = crate::platform::home() else {
        return Vec::new();
    };
    let running = running_emulators();
    sync_in_home(
        &home,
        None,
        Some(username),
        &|emu| running.contains(&emu),
        crate::util::unix_now(),
        &machine_key,
    )
}

pub(crate) fn sync_in_home(
    home: &Path,
    login: Option<&EmulatorLogin<'_>>,
    clear_user: Option<&str>,
    is_running: &dyn Fn(Emulator) -> bool,
    now: u64,
    machine_fn: &dyn Fn() -> Option<String>,
) -> Vec<EmulatorSyncStatus> {
    let mut out = Vec::new();
    for emulator in Emulator::ALL {
        let mut seen = HashSet::new();
        let files: Vec<PathBuf> = config_candidates(home, emulator)
            .into_iter()
            .filter(|p| p.is_file())
            .filter(|p| {
                let key = fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                seen.insert(key)
            })
            .collect();
        if files.is_empty() {
            out.push(EmulatorSyncStatus {
                emulator,
                config: None,
                state: SyncState::NotSetUp,
            });
            continue;
        }
        let busy = is_running(emulator);
        let sp = spec(emulator);
        for config in files {
            let state = if busy {
                SyncState::Running
            } else {
                match login {
                    Some(login) => apply_sign_in_file(&sp, &config, login, now, machine_fn)
                        .map(|()| SyncState::SignedIn)
                        .unwrap_or_else(SyncState::Failed),
                    None => {
                        let matches_user = clear_user
                            .map_or(Ok(true), |u| file_holds_user(&sp, &config, u, machine_fn));
                        matches_user
                            .and_then(|ours| {
                                if ours {
                                    apply_sign_out_file(&sp, &config)
                                } else {
                                    Ok(())
                                }
                            })
                            .map(|()| SyncState::SignedOut)
                            .unwrap_or_else(SyncState::Failed)
                    }
                }
            };
            out.push(EmulatorSyncStatus {
                emulator,
                config: Some(config),
                state,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_preserves_comments_spacing_and_crlf() {
        let sample = "; top\r\n[Achievements]\r\nEnabled = false\r\nUsername=old\r\n\r\n[Other]\r\nKey = 1\r\n";
        let mut ini = Ini::parse(sample);
        ini.set("Achievements", "Enabled", "true", false);
        ini.set("Achievements", "Token", "abc", false);
        assert_eq!(
            ini.render(),
            "; top\r\n[Achievements]\r\nEnabled = true\r\nUsername=old\r\nToken = abc\r\n\r\n[Other]\r\nKey = 1\r\n"
        );
    }

    #[test]
    fn duckstation_aes_token_encryption_round_trips() {
        let enc = encrypt_duckstation_token("AbCdEfGhIj", "player", "0123456789abcdef\n");
        assert_eq!(enc.len(), 24);
        assert_eq!(
            decrypt_duckstation_token(&enc, "player", "0123456789abcdef\n").as_deref(),
            Some("AbCdEfGhIj")
        );
        assert_ne!(
            decrypt_duckstation_token(&enc, "other", "0123456789abcdef\n").as_deref(),
            Some("AbCdEfGhIj")
        );
    }

    #[test]
    fn syncs_all_six_emulators_and_respects_running_and_sign_out_user_check() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();

        let ra = home.join(".config/retroarch/retroarch.cfg");
        let ds = home.join(".local/share/duckstation/settings.ini");
        let pcsx2 = home.join(".config/PCSX2/inis/PCSX2.ini");
        let pcsx2_secrets = home.join(".config/PCSX2/inis/secrets.ini");
        let ppsspp = home.join(".config/ppsspp/PSP/SYSTEM/ppsspp.ini");
        let dolphin = home.join(".config/dolphin-emu/RetroAchievements.ini");
        let flycast = home.join(".config/flycast/emu.cfg");

        for (p, content) in [
            (&ra, "cheevos_password = \"oldpass\"\n"),
            (&ds, "[Cheevos]\nEnabled = false\n"),
            (&pcsx2, "[Achievements]\nEnabled = false\n"),
            (&pcsx2_secrets, "[Achievements]\nToken = \n"),
            (&ppsspp, "[Achievements]\nAchievementsEnable = False\n"),
            (&dolphin, "[Achievements]\nEnabled = False\n"),
            (&flycast, "[achievements]\nEnabled = no\n"),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, content).unwrap();
        }

        let login = EmulatorLogin {
            username: "Hero",
            token: "TOKEN12345",
            hardcore: true,
        };
        let machine = || Some("machine-id-test\n".to_owned());
        let statuses = sync_in_home(
            home,
            Some(&login),
            None,
            &|e| e == Emulator::Flycast,
            1_700_000_000,
            &machine,
        );
        assert!(statuses.iter().any(|s| s.emulator == Emulator::RetroArch && s.state == SyncState::SignedIn));
        assert!(statuses.iter().any(|s| s.emulator == Emulator::DuckStation && s.state == SyncState::SignedIn));
        assert!(statuses.iter().any(|s| s.emulator == Emulator::Pcsx2 && s.state == SyncState::SignedIn));
        assert!(statuses.iter().any(|s| s.emulator == Emulator::Ppsspp && s.state == SyncState::SignedIn));
        assert!(statuses.iter().any(|s| s.emulator == Emulator::Dolphin && s.state == SyncState::SignedIn));
        assert!(statuses.iter().any(|s| s.emulator == Emulator::Flycast && s.state == SyncState::Running));

        let ra_ini = Ini::parse(&fs::read_to_string(&ra).unwrap());
        assert_eq!(ra_ini.get("", "cheevos_username").as_deref(), Some("Hero"));
        assert_eq!(ra_ini.get("", "cheevos_token").as_deref(), Some("TOKEN12345"));
        assert_eq!(ra_ini.get("", "cheevos_password").as_deref(), Some(""));
        assert_eq!(ra_ini.get("", "cheevos_hardcore_mode_enable").as_deref(), Some("true"));

        let ds_ini = Ini::parse(&fs::read_to_string(&ds).unwrap());
        let enc_tok = ds_ini.get("Cheevos", "Token").unwrap();
        assert_eq!(
            decrypt_duckstation_token(&enc_tok, "Hero", "machine-id-test\n").as_deref(),
            Some("TOKEN12345")
        );

        let sec_ini = Ini::parse(&fs::read_to_string(&pcsx2_secrets).unwrap());
        assert_eq!(sec_ini.get("Achievements", "Token").as_deref(), Some("TOKEN12345"));

        assert_eq!(
            fs::read_to_string(ppsspp.with_file_name("ppsspp_retroachievements.dat")).unwrap(),
            "TOKEN12345"
        );

        let dol_ini = Ini::parse(&fs::read_to_string(&dolphin).unwrap());
        assert_eq!(dol_ini.get("Achievements", "ApiToken").as_deref(), Some("TOKEN12345"));
        assert_eq!(dol_ini.get("Achievements", "HardcoreEnabled").as_deref(), Some("True"));

        // Flycast was running so untouched.
        assert_eq!(
            Ini::parse(&fs::read_to_string(&flycast).unwrap()).get("achievements", "Enabled").as_deref(),
            Some("no")
        );

        // Signing out a different username does not clear Hero's credentials.
        sync_in_home(home, None, Some("SomeoneElse"), &|_| false, 1_700_000_000, &machine);
        assert_eq!(
            Ini::parse(&fs::read_to_string(&ra).unwrap()).get("", "cheevos_token").as_deref(),
            Some("TOKEN12345")
        );

        // Signing out Hero clears credentials and removes PPSSPP side file.
        sync_in_home(home, None, Some("Hero"), &|_| false, 1_700_000_000, &machine);
        assert_eq!(
            Ini::parse(&fs::read_to_string(&ra).unwrap()).get("", "cheevos_token").as_deref(),
            Some("")
        );
        assert!(!ppsspp.with_file_name("ppsspp_retroachievements.dat").exists());
    }
}
