use super::read_text;
use crate::{
    model::{ActionTarget, LibraryGame, Report, SteamPlayHistory},
    platform, vdf,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShortcutPlaytime {
    pub playtime_seconds: u64,
    pub recent_2wks_seconds: u64,
    pub last_played: Option<u64>,
}

pub(crate) fn account_configs(report: &Report) -> Vec<(String, PathBuf)> {
    let mut sources = platform::local_sources();
    sources.extend(report.libraries.iter().cloned());
    sources.sort_by_key(|source| source.os != report.host_os);
    let account = report.owned_account.as_deref();
    let mut seen = BTreeSet::new();
    let mut selected = None::<String>;
    let mut configs = Vec::new();
    for source in sources {
        let mut root = PathBuf::from(source.path);
        if root
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("steamapps"))
        {
            root.pop();
        }
        if !seen.insert(root.canonicalize().unwrap_or_else(|_| root.clone())) {
            continue;
        }
        let Some(logins) = read_vdf(&root.join("config/loginusers.vdf")) else {
            continue;
        };
        let Some(users) = logins.get("users").and_then(vdf::Value::entries) else {
            continue;
        };
        let active = users.iter().find(|(id, user)| match account {
            Some(selected) => id == selected,
            None => user.field("MostRecent") == Some("1"),
        });
        let Some((id, _)) = active else { continue };
        let Some(uid) = id
            .parse::<u64>()
            .ok()
            .and_then(|id| id.checked_sub(76561197960265728))
        else {
            continue;
        };
        if selected.as_ref().is_some_and(|selected| selected != id) {
            continue;
        }
        selected.get_or_insert_with(|| id.clone());
        configs.push((id.clone(), root.join(format!("userdata/{uid}/config"))));
    }
    configs
}

pub(crate) fn userdata_dirs(report: &Report) -> Vec<(String, PathBuf)> {
    account_configs(report)
        .into_iter()
        .filter_map(|(id, config)| Some((id, config.parent()?.to_path_buf())))
        .collect()
}

pub(crate) fn launch_options(report: &Report, appid: &str) -> Option<String> {
    for (_, config) in account_configs(report) {
        if let Some(value) = read_localconfig(&config)
            && let Some(app) = apps(&value).and_then(|apps| apps.get(appid))
            && let Some(options) = app.field("LaunchOptions")
        {
            return Some(options.to_owned());
        }
    }
    None
}

pub(crate) fn friends(report: &Report) -> Vec<(String, String)> {
    let mut found = BTreeMap::<String, String>::new();
    for (self_id, config) in account_configs(report) {
        let Some(value) = read_localconfig(&config) else {
            continue;
        };
        let Some(entries) = value
            .get("UserLocalConfigStore")
            .and_then(|store| store.get("friends"))
            .and_then(vdf::Value::entries)
        else {
            continue;
        };
        for (key, entry) in entries {
            let Ok(account_id) = key.parse::<u64>() else {
                continue;
            };
            let steam_id = (account_id + 76561197960265728).to_string();
            if steam_id == self_id {
                continue;
            }
            let name = entry
                .field("name")
                .or_else(|| entry.field("Name"))
                .unwrap_or("")
                .trim()
                .to_owned();
            found.entry(steam_id).or_insert(name);
        }
    }
    found.into_iter().collect()
}

fn read_vdf(path: &Path) -> Option<vdf::Value> {
    vdf::parse(&read_text(path).ok()?).ok()
}

pub(crate) fn read_localconfig(config: &Path) -> Option<vdf::Value> {
    read_vdf(&config.join("localconfig.vdf"))
}

pub(crate) fn apps(config: &vdf::Value) -> Option<&vdf::Value> {
    ["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]
        .into_iter()
        .try_fold(config, |value, key| value.get(key))
}

pub(crate) fn play_history(app: &vdf::Value) -> SteamPlayHistory {
    SteamPlayHistory {
        last_played: app.field("LastPlayed").and_then(|s| s.parse().ok()),
        minutes_played: app.field("Playtime").and_then(|s| s.parse().ok()),
    }
}

pub(crate) fn hydrate_play_history(report: &mut Report) {
    if report.catalog.iter().all(|game| game.store != "steam") {
        return;
    }
    let history = history_by_app(account_configs(report));
    for game in report
        .catalog
        .iter_mut()
        .filter(|game| game.store == "steam")
    {
        game.steam_play_history = game
            .id
            .parse::<u32>()
            .ok()
            .and_then(|id| history.get(&id).copied());
    }
}

fn history_by_app(configs: Vec<(String, PathBuf)>) -> BTreeMap<u32, SteamPlayHistory> {
    let mut history = BTreeMap::<u32, SteamPlayHistory>::new();
    for (_, config) in configs {
        let Some(value) = read_localconfig(&config) else {
            continue;
        };
        let Some(apps) = apps(&value).and_then(vdf::Value::entries) else {
            continue;
        };
        for (id, app) in apps {
            let Ok(id) = id.parse() else { continue };
            let found = play_history(app);
            if found == SteamPlayHistory::default() {
                continue;
            }
            let game = history.entry(id).or_default();
            game.last_played = game.last_played.max(found.last_played);
            game.minutes_played = game.minutes_played.max(found.minutes_played);
        }
    }
    history
}

pub fn shortcut_playtimes(report: &Report) -> HashMap<u32, ShortcutPlaytime> {
    let mut map: HashMap<u32, ShortcutPlaytime> = HashMap::new();
    for (_, config) in account_configs(report) {
        if let Some(value) = read_localconfig(&config)
            && let Some(entries) = apps(&value).and_then(vdf::Value::entries)
        {
            for (id, app) in entries {
                let Some(appid) = id.parse::<i32>().ok().filter(|&v| v < 0).map(|v| v as u32)
                else {
                    continue;
                };
                let mins = app
                    .field("Playtime")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let recent = app
                    .field("Playtime2wks")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let last = app
                    .field("LastPlayed")
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&t| t > 0);
                if mins == 0 && recent == 0 && last.is_none() {
                    continue;
                }
                let entry = map.entry(appid).or_default();
                entry.playtime_seconds = entry.playtime_seconds.max(mins.saturating_mul(60));
                entry.recent_2wks_seconds = entry.recent_2wks_seconds.max(recent.saturating_mul(60));
                entry.last_played = entry.last_played.max(last);
            }
        }
        if let Ok(bytes) = fs::read(config.join("shortcuts.vdf"))
            && let Ok(parsed) = steam_vdf_parser::parse_shortcuts(&bytes)
            && let Some(root) = parsed.as_obj()
        {
            for (_, shortcuts) in root.iter() {
                let Some(items) = shortcuts.as_obj() else {
                    continue;
                };
                for (_, item) in items.iter() {
                    let Some(obj) = item.as_obj() else {
                        continue;
                    };
                    let appid = obj
                        .get("appid")
                        .and_then(|v| v.as_i32().map(|n| n as u32));
                    let last = obj
                        .get("LastPlayTime")
                        .and_then(|v| v.as_i32().map(|n| n as u32 as u64))
                        .filter(|&t| t > 0);
                    if let (Some(appid), Some(last)) = (appid, last)
                        && let Some(entry) = map.get_mut(&appid)
                    {
                        entry.last_played = entry.last_played.max(Some(last));
                    }
                }
            }
        }
    }
    map
}

pub fn steam_shortcut_appid(game: &LibraryGame) -> Option<u32> {
    if game.store == "steam" {
        return None;
    }
    for action in [game.library.as_ref(), game.launch.as_ref()]
        .into_iter()
        .flatten()
    {
        match &action.target {
            ActionTarget::Url { url } => {
                if let Some(id) = parse_rungameid_shortcut(url) {
                    return Some(id);
                }
            }
            ActionTarget::Command { args, .. } => {
                for arg in args {
                    if let Some(id) = parse_rungameid_shortcut(arg)
                        .or_else(|| parse_steam_appid_env(arg))
                        .or_else(|| parse_compatdata_shortcut(arg))
                    {
                        return Some(id);
                    }
                }
            }
            _ => {}
        }
    }
    for install in &game.installations {
        if let Some(id) = parse_compatdata_shortcut(&install.path) {
            return Some(id);
        }
    }
    None
}

fn parse_rungameid_shortcut(text: &str) -> Option<u32> {
    let raw = text.strip_prefix("steam://rungameid/")?;
    let full = raw.parse::<u64>().ok()?;
    let high = (full >> 32) as u32;
    (high >= 0x8000_0000).then_some(high)
}

fn parse_steam_appid_env(arg: &str) -> Option<u32> {
    let raw = arg.strip_prefix("--env=SteamAppId=")?;
    let id = raw.parse::<u32>().ok()?;
    (id >= 0x8000_0000).then_some(id)
}

fn parse_compatdata_shortcut(path: &str) -> Option<u32> {
    let idx = path.find("compatdata/")?;
    let rest = &path[idx + "compatdata/".len()..];
    let seg = rest.split(['/', '\\']).next()?;
    let id = seg.parse::<u32>().ok()?;
    (id >= 0x8000_0000).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_signed_non_steam_shortcut_ids() {
        assert_eq!(
            parse_rungameid_shortcut("steam://rungameid/12955534523591819264"),
            Some(3016445442)
        );
        assert_eq!(
            parse_steam_appid_env("--env=SteamAppId=3016445442"),
            Some(3016445442)
        );
        assert_eq!(
            parse_compatdata_shortcut("/steamapps/compatdata/3016445442/pfx/drive_c/Games/WoT"),
            Some(3016445442)
        );
        assert_eq!((-1278521854i32) as u32, 3016445442);
    }
}
