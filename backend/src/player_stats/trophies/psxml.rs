use crate::player_stats::{Achievement, AchievementGroup, PlayerStats, TrophyGrade};
use std::{
    borrow::Cow,
    collections::HashSet,
    path::{Path, PathBuf},
};

const NODES_LIMIT: u32 = 200_000;
const MAX_DEPTH: usize = 64;
const MAX_COMM_IDS: usize = 64;
pub const BASE_GROUP_ID: &str = "base";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrophyConf {
    pub npcommid: String,
    pub title: String,
    pub groups: Vec<(String, String)>,
    pub trophies: Vec<Trophy>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trophy {
    pub id: u32,
    pub grade: Option<TrophyGrade>,
    pub hidden: bool,
    pub name: String,
    pub detail: String,
    pub gid: Option<String>,
    pub unlocked: bool,
    pub timestamp: Option<u64>,
}

fn truthy(v: Option<&str>) -> bool {
    matches!(
        v.and_then(|v| v.trim().chars().next()),
        Some('1' | 't' | 'T' | 'y' | 'Y')
    )
}

fn text_of(node: roxmltree::Node<'_, '_>, tag: &str) -> String {
    node.children()
        .find(|c| c.has_tag_name(tag))
        .and_then(|c| c.text())
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn find_pattern(b: &[u8], from: usize, pat: &[u8]) -> usize {
    b.get(from..)
        .and_then(|r| r.windows(pat.len()).position(|w| w == pat))
        .map_or(b.len(), |p| from + p)
}

fn nesting_depth(text: &str) -> usize {
    let b = text.as_bytes();
    let (mut depth, mut max, mut i) = (0usize, 0usize, 0usize);
    while i < b.len() {
        let at = find_pattern(b, i, b"<");
        let rest = b.get(at..).unwrap_or_default();
        i = if rest.starts_with(b"<!--") {
            find_pattern(b, at + 4, b"-->").saturating_add(3)
        } else if rest.starts_with(b"<![CDATA[") {
            find_pattern(b, at + 9, b"]]>").saturating_add(3)
        } else if rest.starts_with(b"<?") {
            find_pattern(b, at + 2, b"?>").saturating_add(2)
        } else if rest.starts_with(b"<!") {
            break;
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            find_pattern(b, at, b">").saturating_add(1)
        } else if rest.is_empty() {
            b.len()
        } else {
            let (mut j, mut quote) = (at + 1, None);
            while let Some(&c) = b.get(j) {
                match quote {
                    Some(q) if c == q => quote = None,
                    Some(_) => {}
                    None if c == b'"' || c == b'\'' => quote = Some(c),
                    None if c == b'>' => break,
                    None => {}
                }
                j += 1;
            }
            if b.get(j.wrapping_sub(1)) != Some(&b'/') {
                depth += 1;
                max = max.max(depth);
            }
            j.saturating_add(1)
        };
    }
    max
}

fn strip_bare_doctype(text: &str) -> Result<Cow<'_, str>, String> {
    let Some(at) = text.find("<!DOCTYPE") else {
        return Ok(text.into());
    };
    let end = text
        .get(at..)
        .and_then(|r| r.find('>'))
        .map(|e| at + e)
        .ok_or("not a trophy list: truncated DOCTYPE")?;
    let decl = text.get(at..=end).unwrap_or_default();
    if decl.contains(['[', '\'', '"']) {
        return Err("not a trophy list: DTD declarations are forbidden".into());
    }
    let before = text.get(..at).unwrap_or_default();
    let after = text.get(end + 1..).unwrap_or_default();
    Ok(format!("{before}{}{after}", " ".repeat(decl.len())).into())
}

pub fn parse(bytes: &[u8]) -> Result<TrophyConf, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end_matches(|c: char| c == '\0' || c.is_whitespace());
    let text = strip_bare_doctype(text)?;
    if nesting_depth(&text) > MAX_DEPTH {
        return Err("not a trophy list: nested too deep".into());
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: NODES_LIMIT,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(&text, options)
        .map_err(|e| format!("not a trophy list: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("trophyconf") {
        return Err(format!("not a trophy list: <{}>", root.tag_name().name()));
    }
    let mut conf = TrophyConf {
        npcommid: text_of(root, "npcommid"),
        title: text_of(root, "title-name"),
        ..Default::default()
    };
    let mut seen = HashSet::new();
    let mut seen_groups = HashSet::new();
    for node in root.children().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "group" => {
                if let Some(id) = node.attribute("id").map(str::trim).filter(|s| !s.is_empty())
                    && seen_groups.insert(id.to_owned())
                {
                    conf.groups.push((id.to_owned(), text_of(node, "name")));
                }
            }
            "trophy" => {
                let Some(id) = node
                    .attribute("id")
                    .and_then(|id| id.trim().parse::<u32>().ok())
                else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                conf.trophies.push(Trophy {
                    id,
                    grade: node.attribute("ttype").and_then(TrophyGrade::from_ttype),
                    hidden: truthy(node.attribute("hidden")),
                    name: text_of(node, "name"),
                    detail: text_of(node, "detail"),
                    gid: node
                        .attribute("gid")
                        .map(str::trim)
                        .filter(|g| !g.is_empty())
                        .map(str::to_owned),
                    unlocked: truthy(node.attribute("unlockstate")),
                    timestamp: node
                        .attribute("timestamp")
                        .and_then(|t| t.trim().parse::<u64>().ok())
                        .filter(|&t| t > 0),
                });
            }
            _ => {}
        }
    }
    Ok(conf)
}

pub fn build_stats(
    source: &str,
    conf: &TrophyConf,
    unlock: impl Fn(&Trophy) -> (bool, Option<u64>),
    icon: impl Fn(u32) -> Option<PathBuf>,
) -> PlayerStats {
    let grouped = !conf.groups.is_empty();
    let achievements: Vec<Achievement> = conf
        .trophies
        .iter()
        .map(|t| {
            let (unlocked, unlocked_at) = unlock(t);
            Achievement {
                id: t.id.to_string(),
                name: if t.name.is_empty() {
                    format!("#{}", t.id)
                } else {
                    t.name.clone()
                },
                description: t.detail.clone(),
                icon: icon(t.id)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                unlocked,
                hidden: t.hidden,
                unlocked_at: unlocked_at.filter(|_| unlocked),
                progress: None,
                rarity: None,
                group: grouped.then(|| t.gid.clone().unwrap_or_else(|| BASE_GROUP_ID.to_owned())),
                grade: t.grade,
                points: None,
                hardcore: false,
            }
        })
        .collect();
    let mut groups = Vec::new();
    if grouped {
        groups.push(AchievementGroup {
            id: BASE_GROUP_ID.into(),
            name: String::new(),
            order: Some(0),
            dlc_app_id: Some(0),
            archived: false,
        });
        for (i, (id, name)) in conf.groups.iter().enumerate() {
            groups.push(AchievementGroup {
                id: id.clone(),
                name: name.clone(),
                order: Some(i64::try_from(i).map_or(i64::MAX, |n| n.saturating_add(1))),
                dlc_app_id: Some(1),
                archived: false,
            });
        }
    }
    let total = achievements.len();
    let unlocked_count = achievements.iter().filter(|a| a.unlocked).count();
    PlayerStats {
        account: conf.npcommid.clone(),
        source: source.to_owned(),
        playtime_seconds: None,
        last_played: None,
        achievements,
        total: Some(total),
        unlocked_count: Some(unlocked_count),
        partial: false,
        updated: crate::util::unix_now(),
        groups,
    }
}

pub fn icon_in(dir: &Path, id: u32) -> Option<PathBuf> {
    let file = dir.join(format!("TROP{id:03}.PNG"));
    file.is_file().then_some(file)
}

pub fn comm_ids(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for w in bytes.windows(12) {
        let valid = w.iter().take(4).all(u8::is_ascii_uppercase)
            && w.iter().skip(4).take(5).all(u8::is_ascii_digit)
            && w.get(9) == Some(&b'_')
            && w.iter().skip(10).all(u8::is_ascii_digit);
        if valid {
            let id = String::from_utf8_lossy(w).into_owned();
            if !out.contains(&id) {
                out.push(id);
                if out.len() >= MAX_COMM_IDS {
                    break;
                }
            }
        }
    }
    out
}

pub fn is_comm_id(name: &str) -> bool {
    name.len() == 12 && comm_ids(name.as_bytes()).len() == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE trophyconf>
<trophyconf version="1.1" platform="ps4">
<npcommid>NPWR01234_00</npcommid>
<title-name>The   Game</title-name>
<group id="001"><name>The DLC</name></group>
<trophy id="000" hidden="no" ttype="P" pid="-1"><name>Platinum</name><detail>All trophies.</detail></trophy>
<trophy id="001" hidden="yes" ttype="B" pid="000" unlockstate="true" timestamp="1700000000"><name>First</name><detail>Start.</detail></trophy>
<trophy id="002" hidden="no" ttype="G" pid="-1" gid="001" unlockstate="false"><name>Extra</name></trophy>
<trophy id="001" ttype="S"><name>Duplicate</name></trophy>
</trophyconf>"#;

    #[test]
    fn parses_trophies_groups_and_builds_stats() {
        let conf = parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(conf.npcommid, "NPWR01234_00");
        assert_eq!(conf.title, "The Game");
        assert_eq!(conf.groups, [("001".to_owned(), "The DLC".to_owned())]);
        assert_eq!(conf.trophies.len(), 3);
        assert_eq!(conf.trophies[0].grade, Some(TrophyGrade::Platinum));
        assert!(conf.trophies[1].hidden && conf.trophies[1].unlocked);
        assert_eq!(conf.trophies[2].gid.as_deref(), Some("001"));

        let stats = build_stats("shadPS4", &conf, |t| (t.unlocked, t.timestamp), |_| None);
        assert_eq!(stats.total, Some(3));
        assert_eq!(stats.unlocked_count, Some(1));
        assert_eq!(stats.groups.len(), 2);
        assert_eq!(stats.achievements[0].group.as_deref(), Some("base"));
        assert_eq!(stats.achievements[2].group.as_deref(), Some("001"));
    }

    #[test]
    fn rejects_dtd_entities_deep_nesting_and_never_panics_on_corrupt_inputs() {
        let entity = SAMPLE.replace(
            "<!DOCTYPE trophyconf>",
            r#"<!DOCTYPE trophyconf [<!ENTITY a "aaaa">]>"#,
        );
        assert!(parse(entity.as_bytes()).is_err());

        let deep = format!(
            "<trophyconf>{}{}</trophyconf>",
            "<a>".repeat(20_000),
            "</a>".repeat(20_000)
        );
        assert!(parse(deep.as_bytes()).is_err());

        let mut padded = b"\xEF\xBB\xBF".to_vec();
        padded.extend_from_slice(SAMPLE.as_bytes());
        padded.extend_from_slice(&[0; 32]);
        assert_eq!(parse(&padded).unwrap().trophies.len(), 3);

        let bytes = SAMPLE.as_bytes();
        for end in 0..bytes.len() {
            let _ = parse(&bytes[..end]);
        }
        for mutant in super::super::mutants(bytes, 2000) {
            let _ = parse(&mutant);
            let _ = comm_ids(&mutant);
        }
    }
}
