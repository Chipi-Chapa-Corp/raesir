use super::{Env, entries, game_dirs, newest, plausible_unix, read_capped, same_title};
use crate::player_stats::{Achievement, PlayerStats};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_GPD: u64 = 32 << 20;
const DASHBOARD: u32 = 0xFFFE_07D1;
const SECTION_ACHIEVEMENT: u16 = 1;
const SECTION_IMAGE: u16 = 2;
const SECTION_TITLE: u16 = 4;
const ACHIEVED: u32 = 0x2_0000;
const ACHIEVED_ONLINE: u32 = 0x1_0000;
const SHOW_UNACHIEVED: u32 = 0x8;
const MAX_SLOTS: u32 = 16_384;
const MAX_ITEMS: usize = 4_096;
const MAX_STRING: usize = 4_096;
const MAX_ICON: usize = 2 << 20;
const MAX_ICONS_TOTAL: usize = 32 << 20;

fn be_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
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

fn utf16_at(b: &[u8], at: usize) -> (String, usize) {
    let mut units = Vec::new();
    let mut i = at;
    while let Some(u) = be_u16(b, i) {
        i += 2;
        if u == 0 || units.len() >= MAX_STRING {
            break;
        }
        units.push(u);
    }
    (String::from_utf16_lossy(&units), i)
}

fn is_record(id: u64) -> bool {
    id <= u64::from(u32::MAX)
}

#[derive(Debug)]
pub struct Xdbf<'a> {
    entries: Vec<(u16, u64, &'a [u8])>,
    images: HashMap<u64, &'a [u8]>,
}

impl<'a> Xdbf<'a> {
    pub fn parse(b: &'a [u8]) -> Result<Self, String> {
        if b.get(..4) != Some(b"XDBF".as_slice()) {
            return Err("not an XDBF GPD file".into());
        }
        let field = |at| be_u32(b, at).ok_or_else(|| "GPD: truncated header".to_owned());
        let (slots, used, free_slots) = (field(8)?, field(12)?, field(16)?);
        if slots > MAX_SLOTS || free_slots > MAX_SLOTS || used > slots {
            return Err("GPD: invalid header table counts".into());
        }
        let data_start = 0x18 + 0x12 * slots as usize + 8 * free_slots as usize;
        let mut entries = Vec::with_capacity(used as usize);
        for i in 0..used as usize {
            let at = 0x18 + i * 0x12;
            let (Some(section), Some(id), Some(offset), Some(size)) = (
                be_u16(b, at),
                be_u64(b, at + 2),
                be_u32(b, at + 10),
                be_u32(b, at + 14),
            ) else {
                return Err("GPD: truncated entry table".into());
            };
            let start = data_start
                .checked_add(offset as usize)
                .ok_or("GPD: entry offset overflow")?;
            let data = start
                .checked_add(size as usize)
                .and_then(|end| b.get(start..end))
                .ok_or("GPD: entry extends past end of file")?;
            entries.push((section, id, data));
        }
        let mut images = HashMap::new();
        for (_, id, data) in entries.iter().filter(|(s, _, _)| *s == SECTION_IMAGE) {
            images.entry(*id).or_insert(*data);
        }
        Ok(Self { entries, images })
    }

    fn section(&self, section: u16) -> impl Iterator<Item = (u64, &'a [u8])> + '_ {
        self.entries
            .iter()
            .filter(move |(s, _, _)| *s == section)
            .map(|(_, id, data)| (*id, *data))
    }

    pub fn image(&self, id: u64) -> Option<&'a [u8]> {
        self.images.get(&id).copied()
    }

    pub fn titles(&self) -> Vec<(u32, String)> {
        self.section(SECTION_TITLE)
            .filter(|(id, _)| is_record(*id))
            .take(MAX_ITEMS)
            .filter_map(|(_, d)| Some((be_u32(d, 0)?, utf16_at(d, 0x28).0)))
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpdAchievement {
    pub id: u32,
    pub image_id: u32,
    pub gamerscore: u32,
    pub flags: u32,
    pub unlock_time: u64,
    pub name: String,
    pub description: String,
    pub locked_description: String,
}

pub fn parse_achievements(x: &Xdbf<'_>) -> Vec<GpdAchievement> {
    let mut seen = HashSet::new();
    x.section(SECTION_ACHIEVEMENT)
        .filter(|(id, d)| is_record(*id) && be_u32(d, 0) == Some(0x1C))
        .take(MAX_ITEMS)
        .filter_map(|(_, d)| {
            let (name, at) = utf16_at(d, 0x1C);
            let (description, at) = utf16_at(d, at);
            let (locked_description, _) = utf16_at(d, at);
            Some(GpdAchievement {
                id: be_u32(d, 4)?,
                image_id: be_u32(d, 8)?,
                gamerscore: be_u32(d, 12)?,
                flags: be_u32(d, 16)?,
                unlock_time: be_u64(d, 20)?,
                name,
                description,
                locked_description,
            })
        })
        .filter(|a| seen.insert(a.id))
        .collect()
}

pub fn from_filetime(ft: u64) -> Option<u64> {
    const UNIX_EPOCH_SECS: u64 = 11_644_473_600;
    let secs = (ft / 10_000_000).checked_sub(UNIX_EPOCH_SECS)?;
    plausible_unix(secs)
}

pub fn xex_title_id(b: &[u8]) -> Option<u32> {
    if b.get(..4) != Some(b"XEX2".as_slice()) {
        return None;
    }
    let count = be_u32(b, 0x14)?.min(256) as usize;
    (0..count).find_map(|i| {
        let at = 0x18 + i * 8;
        (be_u32(b, at)? == 0x0004_0006).then_some(())?;
        let info = be_u32(b, at + 4)? as usize;
        be_u32(b, info.checked_add(0x0C)?).filter(|&id| id != 0)
    })
}

fn read_prefix(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(max).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

pub fn game_title_id(roms: &[PathBuf]) -> Option<u32> {
    let xex = roms
        .iter()
        .filter(|r| r.extension().is_some_and(|e| e.eq_ignore_ascii_case("xex")))
        .cloned();
    let defaults = game_dirs(roms, 1)
        .into_iter()
        .map(|d| d.join("default.xex"));
    xex.chain(defaults)
        .filter(|f| f.is_file())
        .find_map(|f| xex_title_id(&read_prefix(&f, 1 << 20)?))
}

pub fn content_roots(env: &Env, extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) && p.is_dir() {
            out.push(p);
        }
    };
    for root in extra_roots {
        push(root.join("content"));
        push(root.clone());
    }
    for d in &env.data_homes {
        push(d.join("Xenia/content"));
    }
    if let Some(docs) = &env.documents {
        push(docs.join("Xenia/content"));
    }
    out
}

fn profiles(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        for user in entries(root) {
            let Some(xuid) = user
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                continue;
            };
            let dir = user.join("FFFE07D1/00010000").join(xuid);
            if dir.is_dir() {
                out.push(dir);
            }
        }
    }
    out
}

fn gpd_name(title_id: u32) -> String {
    format!("{title_id:08X}.gpd")
}

fn title_id_by_name(profiles: &[PathBuf], title: &str) -> Option<u32> {
    profiles.iter().find_map(|p| {
        let bytes = read_capped(&p.join(gpd_name(DASHBOARD)), MAX_GPD).ok()?;
        let x = Xdbf::parse(&bytes).ok()?;
        x.titles()
            .into_iter()
            .find(|(_, name)| same_title(name, title))
            .map(|(id, _)| id)
    })
}

struct IconBudget {
    left: usize,
    seen: HashSet<u32>,
}

fn extract_icon(
    icons_dir: &Path,
    title_id: u32,
    x: &Xdbf<'_>,
    image_id: u32,
    budget: &mut IconBudget,
) -> Option<PathBuf> {
    let png = x
        .image(u64::from(image_id))
        .filter(|d| d.starts_with(b"\x89PNG") && d.len() <= MAX_ICON)?;
    if !budget.seen.contains(&image_id) {
        budget.left = budget.left.checked_sub(png.len())?;
        budget.seen.insert(image_id);
    }
    let file = icons_dir
        .join(format!("{title_id:08X}"))
        .join(format!("{image_id}.png"));
    let same = fs::metadata(&file)
        .ok()
        .is_some_and(|m| m.len() == png.len() as u64);
    if !same {
        crate::gog::tools::write_atomic_bytes(&file, png, false).ok()?;
    }
    Some(file)
}

pub fn read_gpd(gpd: &Path, title_id: u32, icons_dir: &Path) -> Result<Option<PlayerStats>, String> {
    let bytes = read_capped(gpd, MAX_GPD)?;
    let x = Xdbf::parse(&bytes)?;
    let list = parse_achievements(&x);
    if list.is_empty() {
        return Ok(None);
    }
    let mut budget = IconBudget {
        left: MAX_ICONS_TOTAL,
        seen: HashSet::new(),
    };
    let achievements: Vec<Achievement> = list
        .iter()
        .map(|a| {
            let unlocked = a.flags & (ACHIEVED | ACHIEVED_ONLINE) != 0;
            Achievement {
                id: a.id.to_string(),
                name: if a.name.is_empty() {
                    format!("#{}", a.id)
                } else {
                    a.name.clone()
                },
                description: if a.description.is_empty() {
                    a.locked_description.clone()
                } else {
                    a.description.clone()
                },
                icon: extract_icon(icons_dir, title_id, &x, a.image_id, &mut budget)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                unlocked,
                hidden: a.flags & SHOW_UNACHIEVED == 0,
                unlocked_at: if unlocked {
                    from_filetime(a.unlock_time)
                } else {
                    None
                },
                progress: None,
                rarity: None,
                group: None,
                grade: None,
                points: Some(a.gamerscore.min(1000)),
                hardcore: false,
            }
        })
        .collect();
    let total = achievements.len();
    let unlocked_count = achievements.iter().filter(|a| a.unlocked).count();
    Ok(Some(PlayerStats {
        account: format!("{title_id:08X}"),
        source: "Xenia".into(),
        playtime_seconds: None,
        last_played: None,
        achievements,
        total: Some(total),
        unlocked_count: Some(unlocked_count),
        partial: false,
        updated: crate::util::unix_now(),
        groups: Vec::new(),
    }))
}

pub fn load(
    env: &Env,
    extra_roots: &[PathBuf],
    roms: &[PathBuf],
    title: &str,
    icons_dir: &Path,
) -> Option<PlayerStats> {
    let profiles = profiles(&content_roots(env, extra_roots));
    let title_id = game_title_id(roms).or_else(|| {
        (!title.trim().is_empty())
            .then(|| title_id_by_name(&profiles, title))
            .flatten()
    })?;
    let gpd = newest(profiles.iter().map(|p| p.join(gpd_name(title_id))))?;
    read_gpd(&gpd, title_id, icons_dir).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FT_2023: u64 = (11_644_473_600 + 1_700_000_000) * 10_000_000;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect()
    }

    fn build_xdbf(entries: &[(u16, u64, Vec<u8>)]) -> Vec<u8> {
        let slots = entries.len() as u32 + 2;
        let free_slots = 2u32;
        let mut b = b"XDBF".to_vec();
        for v in [0x10000u32, slots, entries.len() as u32, free_slots, 1] {
            b.extend(v.to_be_bytes());
        }
        let mut data: Vec<u8> = Vec::new();
        let mut table: Vec<u8> = Vec::new();
        for (section, id, d) in entries {
            table.extend(section.to_be_bytes());
            table.extend(id.to_be_bytes());
            table.extend((data.len() as u32).to_be_bytes());
            table.extend((d.len() as u32).to_be_bytes());
            data.extend(d);
        }
        table.resize(0x12 * slots as usize, 0);
        b.extend(table);
        b.extend(vec![0u8; 8 * free_slots as usize]);
        b.extend(data);
        b
    }

    fn gpd_achievement(
        id: u32,
        image: u32,
        score: u32,
        flags: u32,
        time: u64,
        name: &str,
        desc: &str,
        locked: &str,
    ) -> Vec<u8> {
        let mut d = Vec::new();
        for v in [0x1Cu32, id, image, score, flags] {
            d.extend(v.to_be_bytes());
        }
        d.extend(time.to_be_bytes());
        d.extend(utf16(name));
        d.extend(utf16(desc));
        d.extend(utf16(locked));
        d
    }

    fn sample_gpd() -> Vec<u8> {
        build_xdbf(&[
            (1, 0x1_0000_0000, vec![0u8; 0x40]),
            (
                1,
                1,
                gpd_achievement(
                    1,
                    10,
                    20,
                    ACHIEVED | SHOW_UNACHIEVED,
                    FT_2023,
                    "First",
                    "Did it.",
                    "Do it.",
                ),
            ),
            (
                1,
                2,
                gpd_achievement(2, 11, 50, 0, 0, "Secret", "", "Keep going."),
            ),
            (2, 10, b"\x89PNG\r\n\x1a\nimage".to_vec()),
            (2, 11, b"not a png".to_vec()),
        ])
    }

    fn sample_xex(title_id: u32) -> Vec<u8> {
        let mut b = b"XEX2".to_vec();
        b.extend([0u8; 0x10]);
        b.extend(1u32.to_be_bytes());
        b.extend(0x0004_0006u32.to_be_bytes());
        b.extend(0x28u32.to_be_bytes());
        b.resize(0x28, 0);
        b.extend([0u8; 0x0C]);
        b.extend(title_id.to_be_bytes());
        b
    }

    #[test]
    fn parses_gpd_xex_and_dashboard_and_survives_fuzzing() {
        let d = tempfile::tempdir().unwrap();
        let env = Env {
            home: d.path().to_path_buf(),
            data_homes: vec![d.path().join("share")],
            ..Default::default()
        };
        let profile = d
            .path()
            .join("share/Xenia/content/E030000012345678/FFFE07D1/00010000/E030000012345678");
        fs::create_dir_all(&profile).unwrap();
        let gpd = sample_gpd();
        fs::write(profile.join("4D5307E6.gpd"), &gpd).unwrap();
        let mut title = 0x4D53_07E6u32.to_be_bytes().to_vec();
        title.resize(0x28, 0);
        title.extend(utf16("Halo 3"));
        fs::write(
            profile.join("FFFE07D1.gpd"),
            build_xdbf(&[(4, 0x4D53_07E6, title)]),
        )
        .unwrap();

        let game = d.path().join("games/Halo3");
        fs::create_dir_all(&game).unwrap();
        let xex = game.join("default.xex");
        fs::write(&xex, sample_xex(0x4D53_07E6)).unwrap();

        let icons = d.path().join("icons");
        let stats = load(&env, &[], &[xex], "Whatever", &icons).unwrap();
        assert_eq!(stats.source, "Xenia");
        assert_eq!(stats.total, Some(2));
        assert_eq!(stats.unlocked_count, Some(1));
        assert_eq!(stats.achievements[0].unlocked_at, Some(1_700_000_000));
        assert_eq!(stats.achievements[0].points, Some(20));
        assert_eq!(
            fs::read(&stats.achievements[0].icon).unwrap(),
            b"\x89PNG\r\n\x1a\nimage"
        );
        assert!(stats.achievements[1].hidden && stats.achievements[1].icon.is_empty());

        let by_title = load(&env, &[], &[], "HALO 3", &icons).unwrap();
        assert_eq!(by_title.unlocked_count, Some(1));

        for end in 0..gpd.len() {
            if let Ok(x) = Xdbf::parse(&gpd[..end]) {
                let _ = parse_achievements(&x);
                let _ = x.titles();
            }
        }
        for mutant in super::super::mutants(&gpd, 3000) {
            if let Ok(x) = Xdbf::parse(&mutant) {
                let _ = (parse_achievements(&x), x.titles(), x.image(10));
            }
            let _ = xex_title_id(&mutant);
        }
    }
}
