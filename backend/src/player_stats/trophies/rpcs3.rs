use super::{
    Env, MAX_XML, entries, from_rtc_tick, game_dirs, modified, psxml, read_capped, same_title,
};
use crate::player_stats::PlayerStats;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

const MAX_TROPUSR: u64 = 1 << 20;
const FLATPAK_ID: &str = "net.rpcs3.RPCS3";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unlock {
    pub unlocked: bool,
    pub ticks: [u64; 2],
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn be_u64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(
        b.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

pub fn config_roots(env: &Env, extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    for root in extra_roots {
        if root.join("dev_hdd0").is_dir()
            || root.join("config/vfs.yml").is_file()
            || root.join("vfs.yml").is_file()
        {
            push(root.clone());
        }
    }
    push(env.flatpak(FLATPAK_ID, "config").join("rpcs3"));
    for c in &env.config_homes {
        push(c.join("rpcs3"));
    }
    out
}

pub fn hdd0_of(root: &Path) -> PathBuf {
    let default = root.join("dev_hdd0");
    let vfs = [root.join("config/vfs.yml"), root.join("vfs.yml")];
    let Some(bytes) = vfs.iter().find_map(|f| read_capped(f, 1 << 16).ok()) else {
        return default;
    };
    let text = String::from_utf8_lossy(&bytes);
    let Some(value) = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("/dev_hdd0/:"))
    else {
        return default;
    };
    let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
    if value.is_empty() {
        return default;
    }
    let mut emu_dir = root.to_string_lossy().into_owned();
    if !emu_dir.ends_with(std::path::MAIN_SEPARATOR) {
        emu_dir.push(std::path::MAIN_SEPARATOR);
    }
    let path = PathBuf::from(value.replace("$(EmulatorDir)", &emu_dir));
    if path.is_absolute() { path } else { default }
}

fn trophy_dirs(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        for user in entries(&hdd0_of(root).join("home")) {
            let is_user = user
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.len() == 8 && n.bytes().all(|b| b.is_ascii_digit()));
            let dir = user.join("trophy");
            if is_user && dir.is_dir() {
                out.push(dir);
            }
        }
    }
    out
}

pub fn game_comm_ids(roms: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    for dir in game_dirs(roms, 3) {
        for tropdir in [dir.join("TROPDIR"), dir.join("PS3_GAME/TROPDIR")] {
            for e in entries(&tropdir) {
                if let Some(name) = e
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| psxml::is_comm_id(n))
                    && !out.iter().any(|o| o == name)
                {
                    out.push(name.to_owned());
                }
            }
        }
    }
    out
}

pub fn parse_tropusr(b: &[u8]) -> Result<HashMap<u32, Unlock>, String> {
    const MAGIC: u32 = 0x818F_54AD;
    const ENTRY6: usize = 0x60;
    const MAX_TABLES: u32 = 64;
    const MAX_TROPHIES: u32 = 4096;
    if be_u32(b, 0) != Some(MAGIC) {
        return Err("TROPUSR.DAT: invalid magic".into());
    }
    let tables = be_u32(b, 8).ok_or("TROPUSR.DAT: truncated header")?;
    if tables > MAX_TABLES {
        return Err(format!("TROPUSR.DAT: too many tables ({tables})"));
    }
    let mut out = HashMap::new();
    for t in 0..tables as usize {
        let at = 0x30 + t * 0x20;
        let kind = be_u32(b, at).ok_or("TROPUSR.DAT: truncated table header")?;
        if kind != 6 {
            continue;
        }
        let count = be_u32(b, at + 0x0C).ok_or("TROPUSR.DAT: truncated count")?;
        if count > MAX_TROPHIES {
            return Err(format!("TROPUSR.DAT: too many trophies ({count})"));
        }
        let offset = usize::try_from(be_u64(b, at + 0x10).ok_or("TROPUSR.DAT: truncated offset")?)
            .map_err(|_| "TROPUSR.DAT: invalid offset")?;
        for i in 0..count as usize {
            let entry = i
                .checked_mul(ENTRY6)
                .and_then(|o| o.checked_add(offset))
                .filter(|&e| e < b.len())
                .ok_or("TROPUSR.DAT: entry offset out of bounds")?;
            let (Some(id), Some(state), Some(t1), Some(t2)) = (
                be_u32(b, entry + 0x10),
                be_u32(b, entry + 0x14),
                be_u64(b, entry + 0x20),
                be_u64(b, entry + 0x28),
            ) else {
                return Err("TROPUSR.DAT: truncated trophy entry".into());
            };
            out.insert(
                id,
                Unlock {
                    unlocked: state == 1,
                    ticks: [t2, t1],
                },
            );
        }
    }
    Ok(out)
}

pub fn read_dir(dir: &Path) -> Result<Option<PlayerStats>, String> {
    let conf_bytes = read_capped(&dir.join("TROPCONF.SFM"), MAX_XML)?;
    let conf = psxml::parse(&conf_bytes)?;
    if conf.trophies.is_empty() {
        return Ok(None);
    }
    let usr_file = dir.join("TROPUSR.DAT");
    let unlocks = if usr_file.is_file() {
        let bytes = read_capped(&usr_file, MAX_TROPUSR)?;
        parse_tropusr(&bytes)?
    } else {
        HashMap::new()
    };
    let stats = psxml::build_stats(
        "RPCS3",
        &conf,
        |t| {
            unlocks
                .get(&t.id)
                .filter(|u| u.unlocked)
                .map_or((false, None), |u| {
                    (true, u.ticks.iter().find_map(|&tick| from_rtc_tick(tick)))
                })
        },
        |id| psxml::icon_in(dir, id),
    );
    Ok(Some(stats))
}

fn locate(dirs: &[PathBuf], roms: &[PathBuf], title: &str) -> Option<PathBuf> {
    let ids = game_comm_ids(roms);
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|d| ids.iter().map(move |id| d.join(id)))
        .filter(|d| d.join("TROPCONF.SFM").is_file())
        .collect();
    if found.is_empty() && !title.trim().is_empty() {
        found = dirs
            .iter()
            .flat_map(|d| entries(d))
            .filter(|d| {
                d.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(psxml::is_comm_id)
            })
            .filter(|d| {
                read_capped(&d.join("TROPCONF.SFM"), MAX_XML)
                    .ok()
                    .and_then(|b| psxml::parse(&b).ok())
                    .is_some_and(|c| same_title(&c.title, title))
            })
            .collect();
    }
    found.into_iter().max_by_key(|d| {
        modified(&d.join("TROPUSR.DAT")).or_else(|| modified(&d.join("TROPCONF.SFM")))
    })
}

pub fn load(env: &Env, extra_roots: &[PathBuf], roms: &[PathBuf], title: &str) -> Option<PlayerStats> {
    let dir = locate(&trophy_dirs(&config_roots(env, extra_roots)), roms, title)?;
    read_dir(&dir).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_stats::TrophyGrade;

    const TICK_2023: u64 = 62_135_596_800_000_000 + 1_700_000_000_000_000;

    fn make_tropusr(trophies: &[(u32, bool, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 0x30];
        b[0..4].copy_from_slice(&0x818F_54ADu32.to_be_bytes());
        b[8..12].copy_from_slice(&2u32.to_be_bytes());
        let t4 = 0x30 + 2 * 0x20;
        let t6 = t4 + trophies.len() * 0x50;
        let header = |kind: u32, size: u32, offset: usize| {
            let mut h = vec![0u8; 0x20];
            h[0..4].copy_from_slice(&kind.to_be_bytes());
            h[4..8].copy_from_slice(&size.to_be_bytes());
            h[8..12].copy_from_slice(&1u32.to_be_bytes());
            h[12..16].copy_from_slice(&(trophies.len() as u32).to_be_bytes());
            h[16..24].copy_from_slice(&(offset as u64).to_be_bytes());
            h
        };
        b.extend(header(4, 0x50, t4));
        b.extend(header(6, 0x60, t6));
        for (id, _, _) in trophies {
            let mut e = vec![0u8; 0x50];
            e[0..4].copy_from_slice(&4u32.to_be_bytes());
            e[0x10..0x14].copy_from_slice(&id.to_be_bytes());
            b.extend(e);
        }
        for (id, on, tick) in trophies {
            let mut e = vec![0u8; 0x60];
            e[0..4].copy_from_slice(&6u32.to_be_bytes());
            e[0x10..0x14].copy_from_slice(&id.to_be_bytes());
            e[0x14..0x18].copy_from_slice(&u32::from(*on).to_be_bytes());
            e[0x20..0x28].copy_from_slice(&tick.to_be_bytes());
            e[0x28..0x30].copy_from_slice(&tick.to_be_bytes());
            b.extend(e);
        }
        b
    }

    const CONF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<trophyconf version="1.0" policy="large">
<npcommid>NPWR00001_00</npcommid>
<title-name>Demon's Souls</title-name>
<trophy id="000" hidden="no" ttype="P" pid="-1"><name>Demon's Souls</name><detail>All trophies.</detail></trophy>
<trophy id="001" hidden="no" ttype="B" pid="000"><name>Rescuer</name><detail>Rescue someone.</detail></trophy>
<trophy id="002" hidden="yes" ttype="G" pid="000"><name>Secret</name><detail>Spoiler.</detail></trophy>
</trophyconf>"#;

    #[test]
    fn parses_tropusr_and_survives_truncation_and_fuzz_mutations() {
        let bytes = make_tropusr(&[(0, false, 0), (1, true, TICK_2023), (2, false, 0)]);
        let parsed = parse_tropusr(&bytes).unwrap();
        assert_eq!(parsed.len(), 3);
        assert!(parsed[&1].unlocked);
        assert!(!parsed[&2].unlocked);

        for end in 0..bytes.len() {
            let _ = parse_tropusr(&bytes[..end]);
        }
        for mutant in super::super::mutants(&bytes, 3000) {
            let _ = parse_tropusr(&mutant);
        }
        let mut overflow = bytes.clone();
        overflow[0x30 + 0x20 + 0x10..0x30 + 0x20 + 0x18].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(parse_tropusr(&overflow).is_err());
    }

    #[test]
    fn locates_pack_by_tropdir_and_title_and_reads_vfs() {
        let d = tempfile::tempdir().unwrap();
        let env = Env {
            home: d.path().to_path_buf(),
            config_homes: vec![d.path().join(".config")],
            ..Default::default()
        };
        let game = d.path().join("games/BLUS30443");
        std::fs::create_dir_all(game.join("PS3_GAME/USRDIR")).unwrap();
        std::fs::create_dir_all(game.join("PS3_GAME/TROPDIR/NPWR00001_00")).unwrap();
        let eboot = game.join("PS3_GAME/USRDIR/EBOOT.BIN");
        std::fs::write(&eboot, b"x").unwrap();
        let pack = d
            .path()
            .join(".config/rpcs3/dev_hdd0/home/00000001/trophy/NPWR00001_00");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("TROPCONF.SFM"), CONF).unwrap();
        std::fs::write(pack.join("TROP001.PNG"), b"png").unwrap();
        std::fs::write(
            pack.join("TROPUSR.DAT"),
            make_tropusr(&[(0, false, 0), (1, true, TICK_2023), (2, false, 0)]),
        )
        .unwrap();

        let stats = load(&env, &[], &[eboot], "Demon's Souls").unwrap();
        assert_eq!(stats.source, "RPCS3");
        assert_eq!(stats.total, Some(3));
        assert_eq!(stats.unlocked_count, Some(1));
        assert_eq!(stats.achievements[1].unlocked_at, Some(1_700_000_000));
        assert_eq!(stats.achievements[1].grade, Some(TrophyGrade::Bronze));
        assert_eq!(Path::new(&stats.achievements[1].icon), pack.join("TROP001.PNG"));

        let by_title = load(&env, &[], &[], "DEMONS SOULS").unwrap();
        assert_eq!(by_title.unlocked_count, Some(1));

        let root = d.path().join("custom-rpcs3");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("vfs.yml"), "/dev_hdd0/: \"$(EmulatorDir)hdd/\"\n").unwrap();
        assert_eq!(hdd0_of(&root), root.join("hdd/"));
    }
}
