use super::glob::RomGlob;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const SKIP_DIRS: &[&str] = &[
    "bios",
    "firmware",
    "saves",
    "save",
    "savestates",
    "states",
    "cheats",
    "sysdata",
    "sys",
    "system",
    ".git",
    "media",
    "manuals",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedRom {
    pub title: String,
    pub path: String,
    pub cover: Option<String>,
}

pub fn clean_rom_title(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    for ch in raw.chars() {
        match ch {
            '(' => paren_depth += 1,
            ')' if paren_depth > 0 => paren_depth -= 1,
            '[' => bracket_depth += 1,
            ']' if bracket_depth > 0 => bracket_depth -= 1,
            _ if paren_depth > 0 || bracket_depth > 0 => {}
            '\u{2019}' | '`' => stripped.push('\''),
            '\u{2122}' | '\u{00AE}' | '\u{00A9}' => {}
            '_' => stripped.push(' '),
            other => stripped.push(other),
        }
    }
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title_from_filename(name: &str) -> String {
    let stem = strip_extension(name);
    let cleaned = clean_rom_title(stem);
    if cleaned.is_empty() {
        stem.to_owned()
    } else {
        cleaned
    }
}

fn strip_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(index) if index > 0 => &name[..index],
        _ => name,
    }
}

fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

fn strip_disc_tags(name: &str) -> String {
    let stem = strip_extension(name);
    let mut out = String::with_capacity(stem.len());
    let chars: Vec<char> = stem.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '(' || chars[i] == '[' {
            let close = if chars[i] == '(' { ')' } else { ']' };
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == close) {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                if is_disc_tag(&inner) {
                    i += rel + 2;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_disc_tag(inner: &str) -> bool {
    inner.split(',').any(|part| {
        let lower = part.trim().to_ascii_lowercase();
        ["disc", "disk", "side"].iter().any(|word| {
            lower
                .strip_prefix(word)
                .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric() && c != '_'))
        })
    })
}

fn is_switch_update_or_dlc(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("[upd")
        || lower.contains("[dlc")
        || lower.contains("(upd")
        || lower.contains("(dlc")
        || lower.contains("[update")
    {
        return true;
    }
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(end) = bytes[i + 1..].iter().position(|&b| b == b']')
        {
            let tag = &lower[i + 1..i + 1 + end];
            if tag.len() == 16
                && tag.starts_with("01")
                && tag.bytes().all(|b| b.is_ascii_hexdigit())
                && !tag.ends_with("000")
            {
                return true;
            }
            i += end + 2;
        } else {
            i += 1;
        }
    }
    false
}

fn wiiu_rpx_is_update_or_dlc(path: &Path) -> bool {
    let Some(code_dir) = path.parent() else {
        return false;
    };
    if !code_dir
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("code"))
    {
        return false;
    }
    let Some(game_dir) = code_dir.parent() else {
        return false;
    };
    let Ok(meta) = fs::read_to_string(game_dir.join("meta/meta.xml")) else {
        return false;
    };
    let Ok(doc) = roxmltree::Document::parse(&meta) else {
        return false;
    };
    doc.descendants()
        .find(|n| n.has_tag_name("title_id"))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_ascii_uppercase())
        .is_some_and(|id| id.starts_with("0005000E") || id.starts_with("0005000C"))
}

fn wiiu_rpx_title(path: &Path) -> Option<String> {
    let code_dir = path.parent()?;
    if !code_dir
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("code"))
    {
        return None;
    }
    let game_dir = code_dir.parent()?;
    if let Ok(meta) = fs::read_to_string(game_dir.join("meta/meta.xml"))
        && let Ok(doc) = roxmltree::Document::parse(&meta)
        && let Some(title) = doc
            .descendants()
            .find(|n| n.has_tag_name("longname_en") || n.has_tag_name("shortname_en"))
            .and_then(|n| n.text())
            .map(|t| {
                t.lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|t| !t.is_empty())
    {
        return Some(title);
    }
    let folder = game_dir.file_name()?.to_str()?;
    let cleaned = clean_rom_title(folder);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn read_m3u_entries(file: &Path) -> Vec<PathBuf> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let parent = file.parent().unwrap_or_else(|| Path::new(""));
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let candidate = Path::new(line);
            if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                parent.join(candidate)
            }
        })
        .collect()
}

fn sibling_cover(rom: &Path) -> Option<String> {
    let stem = rom.file_stem()?.to_string_lossy();
    let parent = rom.parent()?;
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let exact = parent.join(format!("{stem}.{ext}"));
        if exact.is_file() {
            return Some(exact.to_string_lossy().into_owned());
        }
    }
    None
}

fn normalize_path_key(path: &Path) -> String {
    let raw = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/");
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw
    }
}

fn walk_files(dir: &Path, recursive: bool, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for path in children {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if !recursive && depth > 0 {
                continue;
            }
            if SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            walk_files(&path, recursive, depth + 1, out);
        } else if meta.is_file() {
            out.push(path);
        }
    }
}

struct Candidate {
    path: PathBuf,
    title: String,
    distinct: String,
    title_from_dir: bool,
}

pub fn scan_directory(
    directory: &Path,
    extensions: &[String],
    rom_glob: Option<&str>,
    scan_subfolders: bool,
) -> Vec<ScannedRom> {
    if !directory.is_dir() {
        return Vec::new();
    }
    let ext_set: HashSet<String> = extensions
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect();

    let mut files = Vec::new();
    let compiled_glob = rom_glob
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|pattern| RomGlob::parse(pattern).ok());

    let recursive = compiled_glob
        .as_ref()
        .map_or(scan_subfolders, RomGlob::needs_subfolders);
    walk_files(directory, recursive, 0, &mut files);

    let mut skip_children: HashSet<String> = HashSet::new();
    let mut candidates: Vec<Candidate> = Vec::new();

    for path in files {
        let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let ext = extension_lower(&path);
        if let Some(glob) = &compiled_glob {
            let rel = path
                .strip_prefix(directory)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let Some(hit) = glob.matches(&rel) else {
                continue;
            };
            if ext == "m3u" {
                for child in read_m3u_entries(&path) {
                    skip_children.insert(normalize_path_key(&child));
                }
            }
            let (title, distinct) = match hit.title {
                Some(raw) => {
                    let clean = clean_rom_title(&raw);
                    let title = if clean.is_empty() { raw.clone() } else { clean };
                    let distinct = if hit.title_from_dir {
                        raw
                    } else {
                        strip_disc_tags(file_name)
                    };
                    (title, distinct)
                }
                None => (title_from_filename(file_name), strip_disc_tags(file_name)),
            };
            candidates.push(Candidate {
                path,
                title,
                distinct,
                title_from_dir: hit.title_from_dir,
            });
        } else {
            if !ext_set.is_empty() && !ext_set.contains(&ext) {
                continue;
            }
            if matches!(ext.as_str(), "nsp" | "xci") && is_switch_update_or_dlc(file_name) {
                continue;
            }
            if ext == "rpx" && wiiu_rpx_is_update_or_dlc(&path) {
                continue;
            }
            if ext == "m3u" {
                for child in read_m3u_entries(&path) {
                    skip_children.insert(normalize_path_key(&child));
                }
            }
            let (title, title_from_dir) = if ext == "rpx"
                && let Some(wiiu_title) = wiiu_rpx_title(&path)
            {
                (wiiu_title, true)
            } else {
                (title_from_filename(file_name), false)
            };
            candidates.push(Candidate {
                title,
                distinct: strip_disc_tags(file_name),
                path,
                title_from_dir,
            });
        }
    }

    let mut groups: HashMap<String, Vec<Candidate>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for candidate in candidates {
        if skip_children.contains(&normalize_path_key(&candidate.path)) {
            continue;
        }
        let parent_key = candidate
            .path
            .parent()
            .map(normalize_path_key)
            .unwrap_or_default();
        let group_key = if candidate.title_from_dir {
            format!("{parent_key}|dir|{}", candidate.title.to_lowercase())
        } else {
            let name = candidate
                .path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("{parent_key}|{}", strip_disc_tags(&name).to_lowercase())
        };
        if !groups.contains_key(&group_key) {
            order.push(group_key.clone());
        }
        groups.entry(group_key).or_default().push(candidate);
    }

    let mut title_counts: HashMap<String, usize> = HashMap::new();
    for group in groups.values() {
        if let Some(first) = group.first() {
            *title_counts.entry(first.title.to_lowercase()).or_insert(0) += 1;
        }
    }

    let mut results = Vec::new();
    for key in order {
        let Some(mut group) = groups.remove(&key) else {
            continue;
        };
        group.sort_by(|a, b| a.path.cmp(&b.path));
        let primary = group.remove(0);
        let title = if title_counts
            .get(&primary.title.to_lowercase())
            .is_some_and(|&count| count > 1)
        {
            primary.distinct
        } else {
            primary.title
        };
        let cover = sibling_cover(&primary.path);
        results.push(ScannedRom {
            title,
            path: primary.path.to_string_lossy().into_owned(),
            cover,
        });
    }
    results.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_rom_titles_and_skips_updates_discs_and_playlists() {
        assert_eq!(
            clean_rom_title("The Legend of Zelda_ Wind Waker (USA) [Rev 1]"),
            "The Legend of Zelda Wind Waker"
        );
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("bios")).unwrap();
        fs::write(root.join("bios/keys.nsp"), b"x").unwrap();
        fs::write(root.join("Super Mario Wonder (USA) [BASE].nsp"), b"x").unwrap();
        fs::write(root.join("Super Mario Wonder (USA) [UPD v1.0.1].nsp"), b"x").unwrap();
        fs::write(root.join("Metroid Prime (USA) (Disc 1).rvz"), b"x").unwrap();
        fs::write(root.join("Metroid Prime (USA) (Disc 2).rvz"), b"x").unwrap();
        fs::write(
            root.join("Resident Evil 4.m3u"),
            "RE4 (Disc 1).rvz\nRE4 (Disc 2).rvz\n",
        )
        .unwrap();
        fs::write(root.join("RE4 (Disc 1).rvz"), b"x").unwrap();
        fs::write(root.join("RE4 (Disc 2).rvz"), b"x").unwrap();

        let exts = ["nsp", "rvz", "m3u"].map(str::to_owned);
        let scanned = scan_directory(root, &exts, None, true);
        let titles: Vec<_> = scanned.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Metroid Prime", "Resident Evil 4", "Super Mario Wonder"]
        );
        assert!(scanned[1].path.ends_with("Resident Evil 4.m3u"));
    }
}
