use std::collections::{HashMap, HashSet};

const MAX_BRACE_EXPANSIONS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobMatch {
    pub title: Option<String>,
    pub title_from_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomGlob {
    source: String,
    alternatives: Vec<Vec<Segment>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    GlobStar,
    Pattern(Vec<Atom>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtKind {
    At,
    Not,
    Plus,
    Question,
    Star,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClassItem {
    Single(char),
    Range(char, char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Atom {
    Literal(Vec<char>),
    AnyChar,
    Star,
    Title,
    CharClass { negated: bool, items: Vec<ClassItem> },
    ExtGlob { kind: ExtKind, alts: Vec<Vec<Atom>> },
}

impl RomGlob {
    pub fn parse(pattern: &str) -> Result<Self, String> {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            return Err("Glob pattern is empty".into());
        }
        let expanded = expand_braces(trimmed)?;
        let mut alternatives = Vec::with_capacity(expanded.len());
        for raw in expanded {
            let segments = parse_path_segments(&raw)?;
            if segments.is_empty() {
                return Err("Glob pattern matches no path".into());
            }
            alternatives.push(segments);
        }
        Ok(Self {
            source: trimmed.to_owned(),
            alternatives,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn needs_subfolders(&self) -> bool {
        self.alternatives
            .iter()
            .any(|segs| segs.len() > 1 || segs.iter().any(|s| matches!(s, Segment::GlobStar)))
    }

    pub fn matches(&self, rel_path: &str) -> Option<GlobMatch> {
        let normalized = rel_path.replace('\\', "/");
        let trimmed = normalized.trim_start_matches("./").trim_start_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return None;
        }
        let orig_parts: Vec<Vec<char>> = parts.iter().map(|p| p.chars().collect()).collect();
        let lower_parts: Vec<Vec<char>> = orig_parts
            .iter()
            .map(|orig| {
                let low: Vec<char> = orig.iter().flat_map(|c| c.to_lowercase()).collect();
                if low.len() == orig.len() {
                    low
                } else {
                    orig.iter().map(char::to_ascii_lowercase).collect()
                }
            })
            .collect();
        for segments in &self.alternatives {
            let mut failed = HashSet::new();
            if let Some(m) = match_segments(segments, 0, &orig_parts, &lower_parts, 0, &mut failed)
            {
                return Some(m);
            }
        }
        None
    }
}

fn is_escapable(c: char) -> bool {
    matches!(
        c,
        '*' | '?' | '[' | ']' | '(' | ')' | '{' | '}' | '!' | '+' | '@' | '|' | '\\' | '$'
    )
}

fn expand_braces(input: &str) -> Result<Vec<String>, String> {
    let mut results = vec![input.to_owned()];
    loop {
        let mut expanded_any = false;
        let mut next = Vec::with_capacity(results.len());
        for item in results {
            match find_brace_group(&item)? {
                Some((start, end, parts)) => {
                    expanded_any = true;
                    let prefix = &item[..start];
                    let suffix = &item[end + 1..];
                    for part in parts {
                        if next.len() >= MAX_BRACE_EXPANSIONS {
                            return Err("Glob pattern has too many brace expansions".into());
                        }
                        next.push(format!("{prefix}{part}{suffix}"));
                    }
                }
                None => next.push(item),
            }
        }
        results = next;
        if !expanded_any {
            break;
        }
    }
    Ok(results)
}

fn find_brace_group(s: &str) -> Result<Option<(usize, usize, Vec<String>)>, String> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = s[i + 1..].chars().next().unwrap();
            if is_escapable(next) {
                i += 1 + next.len_utf8();
                continue;
            }
        }
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            if let Some(rel) = s[i + 2..].find('}') {
                i += 2 + rel + 1;
                continue;
            }
            return Err("Unclosed placeholder in glob pattern".into());
        }
        if bytes[i] == b'{' {
            let start = i;
            let mut depth = 1usize;
            let mut paren_depth = 0usize;
            let mut in_bracket = false;
            let mut part_start = i + 1;
            let mut parts = Vec::new();
            i += 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let next = s[i + 1..].chars().next().unwrap();
                    if is_escapable(next) {
                        i += 1 + next.len_utf8();
                        continue;
                    }
                }
                match bytes[i] {
                    b'[' if !in_bracket => {
                        in_bracket = true;
                        i += 1;
                    }
                    b']' if in_bracket => {
                        in_bracket = false;
                        i += 1;
                    }
                    b'(' if !in_bracket => {
                        paren_depth += 1;
                        i += 1;
                    }
                    b')' if !in_bracket && paren_depth > 0 => {
                        paren_depth -= 1;
                        i += 1;
                    }
                    b'$' if !in_bracket && bytes.get(i + 1) == Some(&b'{') => {
                        let Some(rel) = s[i + 2..].find('}') else {
                            return Err("Unclosed placeholder in glob pattern".into());
                        };
                        i += 2 + rel + 1;
                    }
                    b'{' if !in_bracket => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' if !in_bracket => {
                        depth -= 1;
                        if depth == 0 {
                            parts.push(s[part_start..i].to_owned());
                            if parts.len() > 1 {
                                return Ok(Some((start, i, parts)));
                            }
                            break;
                        }
                        i += 1;
                    }
                    b',' if !in_bracket && depth == 1 && paren_depth == 0 => {
                        parts.push(s[part_start..i].to_owned());
                        part_start = i + 1;
                        i += 1;
                    }
                    _ => {
                        let ch = s[i..].chars().next().unwrap();
                        i += ch.len_utf8();
                    }
                }
            }
            if depth > 0 {
                return Err("Unclosed brace in glob pattern".into());
            }
            i += 1;
            continue;
        }
        let ch = s[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    Ok(None)
}

fn parse_path_segments(raw: &str) -> Result<Vec<Segment>, String> {
    let mut raw_segments = Vec::new();
    let mut cur = String::new();
    let mut paren_depth = 0usize;
    let mut in_bracket = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek()
                && is_escapable(next)
            {
                cur.push(c);
                cur.push(chars.next().unwrap());
                continue;
            }
            if paren_depth == 0 && !in_bracket {
                if !cur.is_empty() && cur != "." {
                    raw_segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                continue;
            }
            cur.push('/');
            continue;
        }
        match c {
            '/' if paren_depth == 0 && !in_bracket => {
                if !cur.is_empty() && cur != "." {
                    raw_segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
            '[' if !in_bracket => {
                in_bracket = true;
                cur.push(c);
            }
            ']' if in_bracket => {
                in_bracket = false;
                cur.push(c);
            }
            '(' if !in_bracket => {
                paren_depth += 1;
                cur.push(c);
            }
            ')' if !in_bracket && paren_depth > 0 => {
                paren_depth -= 1;
                cur.push(c);
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() && cur != "." {
        raw_segments.push(cur);
    }
    let mut segments = Vec::with_capacity(raw_segments.len());
    for seg in raw_segments {
        if seg == "**" {
            if !matches!(segments.last(), Some(Segment::GlobStar)) {
                segments.push(Segment::GlobStar);
            }
        } else {
            let chars: Vec<char> = seg.chars().collect();
            let (atoms, pos) = parse_atoms(&chars, 0, false)?;
            if pos != chars.len() {
                return Err(format!("Unexpected character '{}' in glob pattern", chars[pos]));
            }
            segments.push(Segment::Pattern(atoms));
        }
    }
    Ok(segments)
}

fn push_literal(atoms: &mut Vec<Atom>, ch: char) {
    let lower = ch.to_lowercase().next().unwrap_or(ch);
    if let Some(Atom::Literal(buf)) = atoms.last_mut() {
        buf.push(lower);
    } else {
        atoms.push(Atom::Literal(vec![lower]));
    }
}

fn parse_atoms(chars: &[char], mut i: usize, in_extglob: bool) -> Result<(Vec<Atom>, usize), String> {
    let mut atoms = Vec::new();
    let mut plain_parens = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if in_extglob && plain_parens == 0 && (c == '|' || c == ')') {
            break;
        }
        if c == '\\' {
            if i + 1 < chars.len() {
                push_literal(&mut atoms, chars[i + 1]);
                i += 2;
            } else {
                push_literal(&mut atoms, '\\');
                i += 1;
            }
            continue;
        }
        if c == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
            let Some(rel_end) = chars[i + 2..].iter().position(|&ch| ch == '}') else {
                return Err("Unclosed placeholder in glob pattern".into());
            };
            let name: String = chars[i + 2..i + 2 + rel_end].iter().collect();
            if name.eq_ignore_ascii_case("title") {
                atoms.push(Atom::Title);
            } else {
                return Err(format!("Unknown glob placeholder '${{{name}}}'"));
            }
            i += 2 + rel_end + 1;
            continue;
        }
        if let Some(kind) = extglob_kind(c)
            && i + 1 < chars.len()
            && chars[i + 1] == '('
        {
            let (alts, next_i) = parse_extglob(chars, i + 2)?;
            atoms.push(Atom::ExtGlob { kind, alts });
            i = next_i;
            continue;
        }
        match c {
            '(' if in_extglob => {
                plain_parens += 1;
                push_literal(&mut atoms, c);
                i += 1;
            }
            ')' if in_extglob && plain_parens > 0 => {
                plain_parens -= 1;
                push_literal(&mut atoms, c);
                i += 1;
            }
            '*' => {
                if !matches!(atoms.last(), Some(Atom::Star)) {
                    atoms.push(Atom::Star);
                }
                i += 1;
            }
            '?' => {
                atoms.push(Atom::AnyChar);
                i += 1;
            }
            '[' => {
                let (atom, next_i) = parse_bracket(chars, i)?;
                match atom {
                    Atom::Literal(lit) => {
                        for ch in lit {
                            push_literal(&mut atoms, ch);
                        }
                    }
                    other => atoms.push(other),
                }
                i = next_i;
            }
            _ => {
                push_literal(&mut atoms, c);
                i += 1;
            }
        }
    }
    Ok((atoms, i))
}

fn extglob_kind(c: char) -> Option<ExtKind> {
    match c {
        '@' => Some(ExtKind::At),
        '!' => Some(ExtKind::Not),
        '+' => Some(ExtKind::Plus),
        '?' => Some(ExtKind::Question),
        '*' => Some(ExtKind::Star),
        _ => None,
    }
}

fn parse_extglob(chars: &[char], mut i: usize) -> Result<(Vec<Vec<Atom>>, usize), String> {
    let mut alts = Vec::new();
    loop {
        let (alt, next_i) = parse_atoms(chars, i, true)?;
        alts.push(alt);
        if next_i >= chars.len() {
            return Err("Unclosed '(' in extglob pattern".into());
        }
        match chars[next_i] {
            '|' => i = next_i + 1,
            ')' => return Ok((alts, next_i + 1)),
            other => return Err(format!("Unexpected character '{other}' in extglob pattern")),
        }
    }
}

fn parse_bracket(chars: &[char], start: usize) -> Result<(Atom, usize), String> {
    if start + 2 < chars.len() && chars[start + 1] == '[' && chars[start + 2] == ']' {
        return Ok((Atom::Literal(vec!['[']), start + 3));
    }
    if start + 2 < chars.len() && chars[start + 1] == ']' && chars[start + 2] == ']' {
        return Ok((Atom::Literal(vec![']']), start + 3));
    }
    let Some(rel_end) = chars[start + 1..].iter().position(|&c| c == ']') else {
        return Err("Unclosed '[' in glob pattern".into());
    };
    let end = start + 1 + rel_end;
    let inner = &chars[start + 1..end];
    if inner.is_empty() {
        return Ok((Atom::Literal(vec!['[', ']']), end + 1));
    }
    if inner == ['!'] {
        return Ok((Atom::Literal(vec!['[', '!', ']']), end + 1));
    }
    let negated = inner.len() >= 2 && matches!(inner[0], '!' | '^');
    let body = if negated { &inner[1..] } else { inner };
    let has_range = body.len() >= 3 && body[1..body.len() - 1].contains(&'-');
    let is_rom_tag = !negated
        && !has_range
        && ((inner.len() >= 3 && inner.iter().all(char::is_ascii_uppercase))
            || inner.iter().any(|c| *c == ' ' || *c == '.'));
    if is_rom_tag {
        let mut lit = Vec::with_capacity(inner.len() + 2);
        lit.push('[');
        for &c in inner {
            lit.push(c.to_lowercase().next().unwrap_or(c));
        }
        lit.push(']');
        return Ok((Atom::Literal(lit), end + 1));
    }
    let mut items = Vec::new();
    let mut k = 0;
    while k < body.len() {
        if k + 2 < body.len() && body[k + 1] == '-' {
            let a = body[k].to_lowercase().next().unwrap_or(body[k]);
            let b = body[k + 2].to_lowercase().next().unwrap_or(body[k + 2]);
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            items.push(ClassItem::Range(lo, hi));
            k += 3;
        } else {
            items.push(ClassItem::Single(
                body[k].to_lowercase().next().unwrap_or(body[k]),
            ));
            k += 1;
        }
    }
    Ok((Atom::CharClass { negated, items }, end + 1))
}

type AltMemo = HashMap<(usize, usize, usize), Option<Option<String>>>;

fn match_segments(
    segments: &[Segment],
    si: usize,
    orig_parts: &[Vec<char>],
    lower_parts: &[Vec<char>],
    pi: usize,
    seg_failed: &mut HashSet<(usize, usize)>,
) -> Option<GlobMatch> {
    if si == segments.len() {
        return (pi == orig_parts.len()).then_some(GlobMatch {
            title: None,
            title_from_dir: false,
        });
    }
    if seg_failed.contains(&(si, pi)) {
        return None;
    }
    let res = match &segments[si] {
        Segment::GlobStar => (0..=(orig_parts.len() - pi)).find_map(|consume| {
            match_segments(
                segments,
                si + 1,
                orig_parts,
                lower_parts,
                pi + consume,
                seg_failed,
            )
        }),
        Segment::Pattern(atoms) => {
            if pi >= orig_parts.len() {
                None
            } else {
                let mut failed = HashSet::new();
                let mut alt_memo = HashMap::new();
                let title = match_atoms(
                    atoms,
                    0,
                    &orig_parts[pi],
                    &lower_parts[pi],
                    0,
                    orig_parts[pi].len(),
                    &mut failed,
                    &mut alt_memo,
                )?;
                let rest = match_segments(
                    segments,
                    si + 1,
                    orig_parts,
                    lower_parts,
                    pi + 1,
                    seg_failed,
                )?;
                let is_dir = pi + 1 < orig_parts.len();
                Some(match (title, rest.title) {
                    (Some(t), _) => GlobMatch {
                        title: Some(t),
                        title_from_dir: is_dir,
                    },
                    (None, Some(t)) => GlobMatch {
                        title: Some(t),
                        title_from_dir: rest.title_from_dir,
                    },
                    (None, None) => GlobMatch {
                        title: None,
                        title_from_dir: false,
                    },
                })
            }
        }
    };
    if res.is_none() {
        seg_failed.insert((si, pi));
    }
    res
}

#[allow(clippy::too_many_arguments)]
fn match_atoms(
    atoms: &[Atom],
    ai: usize,
    orig: &[char],
    lower: &[char],
    ci: usize,
    limit: usize,
    failed: &mut HashSet<(usize, usize)>,
    alt_memo: &mut AltMemo,
) -> Option<Option<String>> {
    if ai == atoms.len() {
        return (ci == limit).then_some(None);
    }
    if failed.contains(&(ai, ci)) {
        return None;
    }
    let result = match &atoms[ai] {
        Atom::Literal(lit) => {
            if ci + lit.len() <= limit && lower[ci..ci + lit.len()] == lit[..] {
                match_atoms(
                    atoms,
                    ai + 1,
                    orig,
                    lower,
                    ci + lit.len(),
                    limit,
                    failed,
                    alt_memo,
                )
            } else {
                None
            }
        }
        Atom::AnyChar => (ci < limit).then(|| {
            match_atoms(atoms, ai + 1, orig, lower, ci + 1, limit, failed, alt_memo)
        }).flatten(),
        Atom::CharClass { negated, items } => (ci < limit
            && class_matches(lower[ci], *negated, items))
        .then(|| match_atoms(atoms, ai + 1, orig, lower, ci + 1, limit, failed, alt_memo))
        .flatten(),
        Atom::Star => (ci..=limit).find_map(|end| {
            match_atoms(atoms, ai + 1, orig, lower, end, limit, failed, alt_memo)
        }),
        Atom::Title => {
            if ai + 1 == atoms.len() {
                (ci < limit).then(|| Some(orig[ci..limit].iter().collect()))
            } else {
                ((ci + 1)..=limit).find_map(|end| {
                    let rest_title =
                        match_atoms(atoms, ai + 1, orig, lower, end, limit, failed, alt_memo)?;
                    let captured: String = orig[ci..end].iter().collect();
                    Some(Some(captured).or(rest_title))
                })
            }
        }
        Atom::ExtGlob { kind, alts } => {
            match_extglob(*kind, alts, atoms, ai, orig, lower, ci, limit, failed, alt_memo)
        }
    };
    if result.is_none() {
        failed.insert((ai, ci));
    }
    result
}

fn class_matches(ch: char, negated: bool, items: &[ClassItem]) -> bool {
    let hit = items.iter().any(|item| match *item {
        ClassItem::Single(c) => ch == c,
        ClassItem::Range(lo, hi) => ch >= lo && ch <= hi,
    });
    if negated { !hit } else { hit }
}

#[allow(clippy::too_many_arguments)]
fn match_extglob(
    kind: ExtKind,
    alts: &[Vec<Atom>],
    atoms: &[Atom],
    ai: usize,
    orig: &[char],
    lower: &[char],
    ci: usize,
    limit: usize,
    failed: &mut HashSet<(usize, usize)>,
    alt_memo: &mut AltMemo,
) -> Option<Option<String>> {
    match kind {
        ExtKind::At => (ci..=limit).find_map(|end| {
            let rest = match_atoms(atoms, ai + 1, orig, lower, end, limit, failed, alt_memo)?;
            let inner = match_any_alt(alts, orig, lower, ci, end, alt_memo)?;
            Some(inner.or(rest))
        }),
        ExtKind::Question => {
            if let Some(rest) = match_atoms(atoms, ai + 1, orig, lower, ci, limit, failed, alt_memo)
            {
                return Some(rest);
            }
            ((ci + 1)..=limit).find_map(|end| {
                let rest = match_atoms(atoms, ai + 1, orig, lower, end, limit, failed, alt_memo)?;
                let inner = match_any_alt(alts, orig, lower, ci, end, alt_memo)?;
                Some(inner.or(rest))
            })
        }
        ExtKind::Not => (ci..=limit).find_map(|end| {
            let rest = match_atoms(atoms, ai + 1, orig, lower, end, limit, failed, alt_memo)?;
            match_any_alt(alts, orig, lower, ci, end, alt_memo)
                .is_none()
                .then_some(rest)
        }),
        ExtKind::Star => {
            let mut visited = HashSet::new();
            match_repeat(alts, atoms, ai, orig, lower, ci, limit, 0, &mut visited, failed, alt_memo)
        }
        ExtKind::Plus => {
            let mut visited = HashSet::new();
            match_repeat(alts, atoms, ai, orig, lower, ci, limit, 1, &mut visited, failed, alt_memo)
        }
    }
}

fn match_any_alt(
    alts: &[Vec<Atom>],
    orig: &[char],
    lower: &[char],
    start: usize,
    end: usize,
    alt_memo: &mut AltMemo,
) -> Option<Option<String>> {
    let key = (alts.as_ptr() as usize, start, end);
    if let Some(cached) = alt_memo.get(&key) {
        return cached.clone();
    }
    let res = alts.iter().find_map(|alt| {
        let mut failed = HashSet::new();
        match_atoms(alt, 0, orig, lower, start, end, &mut failed, alt_memo)
    });
    alt_memo.insert(key, res.clone());
    res
}

#[allow(clippy::too_many_arguments)]
fn match_repeat(
    alts: &[Vec<Atom>],
    atoms: &[Atom],
    ai: usize,
    orig: &[char],
    lower: &[char],
    ci: usize,
    limit: usize,
    min_needed: usize,
    visited: &mut HashSet<(usize, usize)>,
    failed: &mut HashSet<(usize, usize)>,
    alt_memo: &mut AltMemo,
) -> Option<Option<String>> {
    if !visited.insert((ci, min_needed)) {
        return None;
    }
    if min_needed == 0
        && let Some(rest) = match_atoms(atoms, ai + 1, orig, lower, ci, limit, failed, alt_memo)
    {
        return Some(rest);
    }
    for next in (ci + 1)..=limit {
        if let Some(first) = match_any_alt(alts, orig, lower, ci, next, alt_memo)
            && let Some(rest) = match_repeat(
                alts,
                atoms,
                ai,
                orig,
                lower,
                next,
                limit,
                min_needed.saturating_sub(1),
                visited,
                failed,
                alt_memo,
            )
        {
            return Some(first.or(rest));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_srm_switch_extglob_and_title_capture() {
        let glob = RomGlob::parse("${title}/@(*[BASE]*.nsp|*.xci)").unwrap();
        let hit = glob
            .matches("Zelda TOTK/0100F2C0 [BASE].nsp")
            .expect("base nsp should match");
        assert_eq!(hit.title.as_deref(), Some("Zelda TOTK"));
        assert!(hit.title_from_dir);
        assert!(glob.matches("Zelda TOTK/0100F2C0 [UPD].nsp").is_none());
        assert!(glob.matches("Mario Wonder/Wonder.xci").is_some());
    }
}
