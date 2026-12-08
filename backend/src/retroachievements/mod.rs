pub mod api;
pub mod consoles;
pub mod emulators;
pub mod hash;

use crate::{player_stats::PlayerStats, storage};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroAccount {
    pub username: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub hardcore: bool,
    #[serde(default = "default_true")]
    pub sync_emulators: bool,
    #[serde(default)]
    pub points: u32,
    #[serde(default)]
    pub softcore_points: u32,
}

fn default_true() -> bool {
    true
}

impl RetroAccount {
    pub fn usable(&self) -> bool {
        !self.username.trim().is_empty()
            && (!self.token.trim().is_empty() || !self.api_key.trim().is_empty())
    }
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("retroachievements")
}

pub fn account_file(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("account.json")
}

pub fn load_account(data_dir: &Path) -> Option<RetroAccount> {
    let bytes = fs::read(account_file(data_dir)).ok()?;
    let account: RetroAccount = serde_json::from_slice(&bytes).ok()?;
    account.usable().then_some(account)
}

pub fn save_account(data_dir: &Path, account: &RetroAccount) -> Result<(), String> {
    let path = account_file(data_dir);
    storage::write_json(&path, account)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn sign_in(
    data_dir: &Path,
    username: &str,
    password: &str,
    api_key: &str,
    hardcore: bool,
    sync_emulators: bool,
) -> Result<(RetroAccount, Vec<emulators::EmulatorSyncStatus>), String> {
    let username = username.trim();
    if username.is_empty() {
        return Err("Enter your RetroAchievements username.".into());
    }
    let password = password.trim();
    let api_key = api_key.trim();
    if password.is_empty() && api_key.is_empty() {
        return Err("Enter your RetroAchievements password or Web API key.".into());
    }
    let mut account = RetroAccount {
        username: username.to_owned(),
        token: String::new(),
        api_key: api_key.to_owned(),
        hardcore,
        sync_emulators,
        points: 0,
        softcore_points: 0,
    };
    if !password.is_empty() {
        let session = api::login_with_password(api::BASE, username, password)?;
        account.username = session.username;
        account.token = session.token;
        account.points = session.points;
        account.softcore_points = session.softcore_points;
    }
    if !api_key.is_empty() {
        let profile = api::validate_web_api_key(api::BASE, &account.username, api_key)?;
        account.username = profile.username;
        account.points = profile.hardcore_points;
        account.softcore_points = profile.softcore_points;
    }
    save_account(data_dir, &account)?;
    let sync = if sync_emulators && !account.token.is_empty() {
        emulators::sync_login(&emulators::EmulatorLogin {
            username: &account.username,
            token: &account.token,
            hardcore: account.hardcore,
        })
    } else {
        Vec::new()
    };
    Ok((account, sync))
}

pub fn sign_out(data_dir: &Path) -> Result<Vec<emulators::EmulatorSyncStatus>, String> {
    let previous = load_account(data_dir);
    let _ = fs::remove_file(account_file(data_dir));
    let sync = if let Some(account) = previous
        && account.sync_emulators
    {
        emulators::sync_sign_out(&account.username)
    } else {
        Vec::new()
    };
    Ok(sync)
}

pub fn sync_configured_emulators(
    data_dir: &Path,
) -> Result<Vec<emulators::EmulatorSyncStatus>, String> {
    let account = load_account(data_dir).ok_or("Not signed in to RetroAchievements")?;
    if account.token.is_empty() {
        return Err("Sign in with your RetroAchievements password once to obtain a token for emulator sync.".into());
    }
    Ok(emulators::sync_login(&emulators::EmulatorLogin {
        username: &account.username,
        token: &account.token,
        hardcore: account.hardcore,
    }))
}

pub fn set_hardcore(
    data_dir: &Path,
    hardcore: bool,
) -> Result<(RetroAccount, Vec<emulators::EmulatorSyncStatus>), String> {
    let mut account = load_account(data_dir).ok_or("Not signed in to RetroAchievements")?;
    account.hardcore = hardcore;
    save_account(data_dir, &account)?;
    let sync = if account.sync_emulators && !account.token.is_empty() {
        emulators::sync_login(&emulators::EmulatorLogin {
            username: &account.username,
            token: &account.token,
            hardcore: account.hardcore,
        })
    } else {
        Vec::new()
    };
    Ok((account, sync))
}

pub fn title_key(title: &str) -> String {
    let mut depth = 0u32;
    let untagged: String = title
        .chars()
        .filter(|c| match c {
            '(' | '[' => {
                depth += 1;
                false
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect();
    untagged
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("the"))
        .collect::<Vec<_>>()
        .join("")
        .to_lowercase()
}

pub fn exact_title_match(list: &[api::ListedGame], title: &str) -> Option<u32> {
    let key = title_key(title);
    if key.is_empty() {
        return None;
    }
    let mut matches = list.iter().filter(|g| title_key(&g.title) == key);
    let first = matches.next()?;
    matches.next().is_none().then_some(first.id)
}

pub fn resolve_and_fetch(
    cache_dir: &Path,
    base: &str,
    account: &RetroAccount,
    roms: &[PathBuf],
    console_hints: &[u32],
    title: &str,
) -> Result<Option<PlayerStats>, String> {
    if !account.usable() {
        return Ok(None);
    }
    let mut lists: HashMap<u32, Vec<api::ListedGame>> = HashMap::new();
    let mut game_id = None;
    'roms: for rom in roms {
        let candidates: Vec<hash::Candidate> = if console_hints.is_empty() {
            hash::candidates(rom)
        } else {
            console_hints
                .iter()
                .filter_map(|&console| {
                    Some(hash::Candidate {
                        console,
                        hash: hash::hash_file(console, rom)?,
                    })
                })
                .collect()
        };
        for c in candidates {
            if !lists.contains_key(&c.console) {
                if let Ok(list) = api::system_games_cached(cache_dir, base, c.console) {
                    lists.insert(c.console, list);
                } else {
                    continue;
                }
            }
            if let Some(found) = lists[&c.console]
                .iter()
                .find(|g| g.hashes.iter().any(|h| h == &c.hash))
                .map(|g| g.id)
            {
                game_id = Some(found);
                break 'roms;
            }
        }
    }
    if game_id.is_none() {
        for &console in console_hints {
            if !lists.contains_key(&console)
                && let Ok(list) = api::system_games_cached(cache_dir, base, console)
            {
                lists.insert(console, list);
            }
            if let Some(list) = lists.get(&console)
                && let Some(found) = exact_title_match(list, title)
            {
                game_id = Some(found);
                break;
            }
        }
    }
    let Some(id) = game_id else {
        return Ok(None);
    };
    let stats = api::fetch_game_progress(base, account, id)?;
    if stats.achievements.is_empty() {
        Ok(None)
    } else {
        Ok(Some(stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_never_persists_password_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let acc = RetroAccount {
            username: "Player".into(),
            token: "connect-token".into(),
            api_key: "web-key".into(),
            hardcore: true,
            sync_emulators: true,
            points: 500,
            softcore_points: 100,
        };
        save_account(dir.path(), &acc).unwrap();
        let raw = fs::read_to_string(account_file(dir.path())).unwrap();
        assert!(!raw.contains("password"));
        assert_eq!(load_account(dir.path()), Some(acc));
    }

    #[test]
    fn title_matching_strips_region_tags_and_leading_the() {
        assert_eq!(
            title_key("The Legend of Zelda: A Link to the Past (USA) [!]"),
            title_key("Legend of Zelda, The: A Link to the Past")
        );
        let list = vec![
            api::ListedGame {
                id: 10,
                title: "Super Mario Bros.".into(),
                achievements: 20,
                hashes: vec![],
            },
            api::ListedGame {
                id: 11,
                title: "Duplicate".into(),
                achievements: 5,
                hashes: vec![],
            },
            api::ListedGame {
                id: 12,
                title: "Duplicate".into(),
                achievements: 5,
                hashes: vec![],
            },
        ];
        assert_eq!(exact_title_match(&list, "Super Mario Bros. (World)"), Some(10));
        assert_eq!(exact_title_match(&list, "Duplicate"), None);
    }
}
