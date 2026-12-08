pub mod psxml;
pub mod rpcs3;
pub mod shadps4;
pub mod xenia;

use crate::{model::LibraryGame, player_stats::PlayerStats};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const MAX_XML: u64 = 8 << 20;
const MAX_ENTRIES: usize = 20_000;

#[derive(Clone, Debug, Default)]
pub struct Env {
    pub home: PathBuf,
    pub config_homes: Vec<PathBuf>,
    pub data_homes: Vec<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub documents: Option<PathBuf>,
}

impl Env {
    pub fn detect() -> Option<Self> {
        let home = crate::platform::home()?;
        let inside = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|d| d.is_absolute() && d.starts_with(&home))
        };
        let homes = |var: &str, default: PathBuf| {
            let mut v: Vec<PathBuf> = inside(var).into_iter().collect();
            if !v.contains(&default) {
                v.push(default);
            }
            v
        };
        let config_homes = homes("XDG_CONFIG_HOME", home.join(".config"));
        let data_homes = homes("XDG_DATA_HOME", home.join(".local/share"));
        let (appdata, documents) = if cfg!(windows) {
            (
                std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute()),
                Some(home.join("Documents")),
            )
        } else {
            (None, None)
        };
        Some(Self {
            home,
            config_homes,
            data_homes,
            appdata,
            documents,
        })
    }

    pub fn flatpak(&self, id: &str, kind: &str) -> PathBuf {
        self.home.join(".var/app").join(id).join(kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrophyEmulator {
    Rpcs3,
    ShadPs4,
    Xenia,
}

pub fn detect_emulator(game: &LibraryGame) -> Option<TrophyEmulator> {
    let hints = [
        game.store.as_str(),
        game.client.as_str(),
        game.source.as_str(),
    ];
    for hint in hints {
        let lower = hint.to_ascii_lowercase();
        if lower.contains("rpcs3") || lower == "ps3" {
            return Some(TrophyEmulator::Rpcs3);
        }
        if lower.contains("shadps4") || lower == "ps4" {
            return Some(TrophyEmulator::ShadPs4);
        }
        if lower.contains("xenia") || lower == "xbox360" || lower == "x360" {
            return Some(TrophyEmulator::Xenia);
        }
    }
    if let Some(launch) = &game.launch
        && let crate::model::ActionTarget::Command { program, args, .. } = &launch.target
    {
        let joined = format!("{program} {}", args.join(" ")).to_ascii_lowercase();
        if joined.contains("rpcs3") {
            return Some(TrophyEmulator::Rpcs3);
        }
        if joined.contains("shadps4") {
            return Some(TrophyEmulator::ShadPs4);
        }
        if joined.contains("xenia") {
            return Some(TrophyEmulator::Xenia);
        }
    }
    for install in &game.installations {
        let path = Path::new(&install.path);
        if path.join("PS3_GAME").is_dir() || path.join("TROPDIR").is_dir() {
            return Some(TrophyEmulator::Rpcs3);
        }
        if path.join("sce_sys/npbind.dat").is_file() {
            return Some(TrophyEmulator::ShadPs4);
        }
        if path.join("default.xex").is_file()
            || path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xex"))
        {
            return Some(TrophyEmulator::Xenia);
        }
    }
    None
}

pub fn load_for_game(game: &LibraryGame, cache_root: &Path) -> Option<PlayerStats> {
    let emulator = detect_emulator(game)?;
    let env = Env::detect()?;
    let roms: Vec<PathBuf> = game
        .installations
        .iter()
        .map(|i| PathBuf::from(&i.path))
        .collect();
    match emulator {
        TrophyEmulator::Rpcs3 => rpcs3::load(&env, &[], &roms, &game.title),
        TrophyEmulator::ShadPs4 => shadps4::load(&env, &[], &roms, &game.title),
        TrophyEmulator::Xenia => xenia::load(
            &env,
            &[],
            &roms,
            &game.title,
            &cache_root.join("_trophy-icons/xenia"),
        ),
    }
}

pub(crate) fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > max {
        return Err(format!("{}: {len} bytes exceeds limit", path.display()));
    }
    let mut bytes = Vec::new();
    file.take(max)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
}

pub(crate) fn entries(dir: &Path) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(rd) => rd.flatten().take(MAX_ENTRIES).map(|e| e.path()).collect(),
        Err(_) => Vec::new(),
    }
}

pub(crate) fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .and_then(|m| m.modified().ok())
}

pub(crate) fn newest(files: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    files
        .into_iter()
        .filter_map(|f| modified(&f).map(|t| (t, f)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, f)| f)
}

pub(crate) fn game_dirs(roms: &[PathBuf], up: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for rom in roms {
        let start = if rom.is_dir() {
            Some(rom.as_path())
        } else {
            rom.parent()
        };
        for dir in start.into_iter().flat_map(Path::ancestors).take(up + 1) {
            if dir.as_os_str().is_empty() || dir.parent().is_none() {
                break;
            }
            if !out.iter().any(|d| d == dir) {
                out.push(dir.to_path_buf());
            }
        }
    }
    out
}

pub(crate) fn same_title(a: &str, b: &str) -> bool {
    let fold = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let (a, b) = (fold(a), fold(b));
    !a.is_empty() && a == b
}

pub(crate) fn plausible_unix(secs: u64) -> Option<u64> {
    const MIN_2005: u64 = 1_104_537_600;
    let max = crate::util::unix_now().saturating_add(86_400);
    (secs >= MIN_2005 && secs <= max).then_some(secs)
}

pub(crate) fn from_rtc_tick(tick: u64) -> Option<u64> {
    const UNIX_EPOCH_TICK: u64 = 62_135_596_800_000_000;
    let micros = tick.checked_sub(UNIX_EPOCH_TICK)?;
    plausible_unix(micros / 1_000_000)
}

#[cfg(test)]
pub(crate) fn mutants(bytes: &[u8], count: usize) -> Vec<Vec<u8>> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    (0..count)
        .map(|_| {
            let mut b = bytes.to_vec();
            for _ in 0..1 + next() % 4 {
                if b.is_empty() {
                    break;
                }
                let at = (next() % b.len() as u64) as usize;
                b[at] = match next() % 3 {
                    0 => 0xFF,
                    1 => 0,
                    _ => next() as u8,
                };
            }
            b
        })
        .collect()
}
