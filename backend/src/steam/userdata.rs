use super::read_text;
use crate::{
    model::{Report, SteamPlayHistory},
    platform, vdf,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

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
