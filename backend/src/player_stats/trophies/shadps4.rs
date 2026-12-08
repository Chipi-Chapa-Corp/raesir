use super::{
    Env, MAX_XML, entries, game_dirs, modified, newest, plausible_unix, psxml, read_capped,
    same_title,
};
use crate::player_stats::PlayerStats;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

const FLATPAK_ID: &str = "net.shadps4.shadPS4";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Pack { pack: PathBuf, save: Option<PathBuf> },
    Legacy { dir: PathBuf },
}

impl Found {
    fn xml_dir(&self) -> PathBuf {
        match self {
            Self::Pack { pack, .. } => pack.join("Xml"),
            Self::Legacy { dir } => dir.join("Xml"),
        }
    }

    fn state_file(&self) -> Option<PathBuf> {
        match self {
            Self::Pack { save, .. } => save.clone(),
            Self::Legacy { dir } => Some(dir.join("Xml/TROP.XML")),
        }
    }

    fn icons(&self) -> PathBuf {
        match self {
            Self::Pack { pack, .. } => pack.join("Icons"),
            Self::Legacy { dir } => dir.join("Icons"),
        }
    }
}

pub fn user_roots(env: &Env, extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) && p.is_dir() {
            out.push(p);
        }
    };
    for root in extra_roots {
        push(root.join("user"));
        push(root.clone());
    }
    push(env.flatpak(FLATPAK_ID, "data").join("shadPS4"));
    for d in &env.data_homes {
        push(d.join("shadPS4"));
    }
    if let Some(a) = &env.appdata {
        push(a.join("shadPS4"));
    }
    out
}

pub fn home_of(user: &Path) -> PathBuf {
    read_capped(&user.join("config.json"), 1 << 20)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("General")?.get("home_dir")?.as_str().map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| user.join("home"))
}

pub fn game_comm_ids(roms: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    for dir in game_dirs(roms, 2) {
        if let Ok(b) = read_capped(&dir.join("sce_sys/npbind.dat"), 1 << 20) {
            for id in psxml::comm_ids(&b) {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    out
}

fn saves_of(user: &Path, comm_id: &str) -> Vec<PathBuf> {
    entries(&home_of(user))
        .into_iter()
        .filter(|d| {
            d.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|d| d.join("trophy").join(format!("{comm_id}.xml")))
        .collect()
}

fn legacy_dirs(user: &Path) -> Vec<PathBuf> {
    entries(&user.join("game_data"))
        .into_iter()
        .flat_map(|game| entries(&game.join("TrophyFiles")))
        .filter(|d| d.join("Xml/TROP.XML").is_file())
        .collect()
}

fn conf_of(file: &Path) -> Option<psxml::TrophyConf> {
    read_capped(file, MAX_XML)
        .ok()
        .and_then(|b| psxml::parse(&b).ok())
}

fn locate(users: &[PathBuf], roms: &[PathBuf], title: &str) -> Option<Found> {
    let ids = game_comm_ids(roms);
    let mut found = Vec::new();
    for user in users {
        for id in &ids {
            let pack = user.join("trophy").join(id);
            if pack.join("Xml").is_dir() {
                found.push(Found::Pack {
                    save: newest(saves_of(user, id)),
                    pack,
                });
            }
        }
    }
    if found.is_empty() && !title.trim().is_empty() {
        for user in users {
            for pack in entries(&user.join("trophy")) {
                let Some(id) = pack
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| psxml::is_comm_id(n))
                    .map(str::to_owned)
                else {
                    continue;
                };
                if conf_of(&pack.join("Xml/TROP.XML")).is_some_and(|c| same_title(&c.title, title))
                {
                    found.push(Found::Pack {
                        save: newest(saves_of(user, &id)),
                        pack,
                    });
                }
            }
        }
    }
    if found.is_empty() {
        for user in users {
            for dir in legacy_dirs(user) {
                let Some(conf) = conf_of(&dir.join("Xml/TROP.XML")) else {
                    continue;
                };
                if ids.contains(&conf.npcommid) || same_title(&conf.title, title) {
                    found.push(Found::Legacy { dir });
                }
            }
        }
    }
    found.into_iter().max_by_key(|f| {
        f.state_file()
            .and_then(|s| modified(&s))
            .or_else(|| modified(&f.xml_dir().join("TROP.XML")))
    })
}

pub fn unlock_time(value: u64) -> Option<u64> {
    plausible_unix(value)
        .or_else(|| plausible_unix(value / 1_000))
        .or_else(|| plausible_unix(value / 1_000_000))
        .or_else(|| plausible_unix(value / 1_000_000_000))
}

pub fn read_found(found: &Found) -> Result<Option<PlayerStats>, String> {
    let state = match found.state_file().filter(|f| f.is_file()) {
        Some(f) => Some(psxml::parse(&read_capped(&f, MAX_XML)?)?),
        None => None,
    };
    let list_path = ["TROP_01.XML", "TROP_18.XML", "TROP.XML"]
        .into_iter()
        .map(|name| found.xml_dir().join(name))
        .find(|f| f.is_file())
        .unwrap_or_else(|| found.xml_dir().join("TROP.XML"));
    let conf = match read_capped(&list_path, MAX_XML).and_then(|b| psxml::parse(&b)) {
        Ok(c) if !c.trophies.is_empty() => c,
        _ if state.as_ref().is_some_and(|s| !s.trophies.is_empty()) => {
            state.clone().unwrap_or_default()
        }
        Ok(_) => return Ok(None),
        Err(e) => return Err(e),
    };
    let unlocks: HashMap<u32, Option<u64>> = state
        .iter()
        .flat_map(|s| s.trophies.iter())
        .filter(|t| t.unlocked)
        .map(|t| (t.id, t.timestamp))
        .collect();
    let icons = found.icons();
    Ok(Some(psxml::build_stats(
        "shadPS4",
        &conf,
        |t| {
            unlocks
                .get(&t.id)
                .map_or((false, None), |ts| (true, ts.and_then(unlock_time)))
        },
        |id| psxml::icon_in(&icons, id),
    )))
}

pub fn load(env: &Env, extra_roots: &[PathBuf], roms: &[PathBuf], title: &str) -> Option<PlayerStats> {
    let found = locate(&user_roots(env, extra_roots), roms, title)?;
    read_found(&found).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<trophyconf version="1.1" platform="ps4">
<npcommid>NPWR10000_00</npcommid>
<title-name>Bloodborne</title-name>
<trophy id="000" hidden="no" ttype="P" pid="-1"><name>Bloodborne</name><detail>All trophies.</detail></trophy>
<trophy id="001" hidden="no" ttype="B" pid="000"><name>Yharnam</name><detail>Arrive.</detail></trophy>
</trophyconf>"#;

    #[test]
    fn reads_modern_and_legacy_shadps4_layouts_and_all_timestamp_units() {
        for v in [
            1_700_000_000u64,
            1_700_000_000_000,
            1_700_000_000_000_000,
            1_700_000_000_000_000_000,
        ] {
            assert_eq!(unlock_time(v), Some(1_700_000_000));
        }
        assert_eq!(unlock_time(5), None);
        assert_eq!(unlock_time(u64::MAX), None);

        let d = tempfile::tempdir().unwrap();
        let env = Env {
            home: d.path().to_path_buf(),
            data_homes: vec![d.path().join(".local/share")],
            ..Default::default()
        };
        let user = d.path().join(".local/share/shadPS4");
        let pack = user.join("trophy/NPWR10000_00");
        std::fs::create_dir_all(pack.join("Xml")).unwrap();
        std::fs::create_dir_all(pack.join("Icons")).unwrap();
        std::fs::write(pack.join("Xml/TROP.XML"), LIST).unwrap();
        std::fs::write(pack.join("Icons/TROP001.PNG"), b"png").unwrap();
        std::fs::create_dir_all(user.join("home/1000/trophy")).unwrap();
        let unlocked_xml = LIST.replace(
            r#"ttype="B" pid="000">"#,
            r#"ttype="B" pid="000" unlockstate="true" timestamp="1700000000">"#,
        );
        std::fs::write(user.join("home/1000/trophy/NPWR10000_00.xml"), unlocked_xml).unwrap();

        let game = d.path().join("games/CUSA00900");
        std::fs::create_dir_all(game.join("sce_sys")).unwrap();
        std::fs::write(game.join("sce_sys/npbind.dat"), b"\x00NPWR10000_00\x00").unwrap();
        let eboot = game.join("eboot.bin");
        std::fs::write(&eboot, b"x").unwrap();

        let stats = load(&env, &[], &[eboot], "Bloodborne").unwrap();
        assert_eq!(stats.source, "shadPS4");
        assert_eq!(stats.total, Some(2));
        assert_eq!(stats.unlocked_count, Some(1));
        assert_eq!(stats.achievements[1].unlocked_at, Some(1_700_000_000));
        assert_eq!(Path::new(&stats.achievements[1].icon), pack.join("Icons/TROP001.PNG"));
    }

    #[test]
    fn corrupt_user_xml_fails_gracefully() {
        let d = tempfile::tempdir().unwrap();
        let env = Env {
            home: d.path().to_path_buf(),
            data_homes: vec![d.path().join("data")],
            ..Default::default()
        };
        let user = d.path().join("data/shadPS4");
        std::fs::create_dir_all(user.join("trophy/NPWR10000_00/Xml")).unwrap();
        std::fs::write(user.join("trophy/NPWR10000_00/Xml/TROP.XML"), LIST).unwrap();
        std::fs::create_dir_all(user.join("home/1000/trophy")).unwrap();
        std::fs::write(user.join("home/1000/trophy/NPWR10000_00.xml"), "<trophyconf><broken").unwrap();
        assert!(load(&env, &[], &[], "Bloodborne").is_none());
    }
}
