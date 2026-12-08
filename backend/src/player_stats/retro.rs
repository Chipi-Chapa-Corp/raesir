use super::*;
use crate::retroachievements::{self, api, consoles};

const PC_STORES: [&str; 8] = [
    "steam",
    "epic",
    "epic_v2",
    "gog",
    "ea",
    "ubisoft",
    "xbox",
    "wargaming",
];

fn rom_paths(game: &LibraryGame) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for install in &game.installations {
        let p = PathBuf::from(&install.path);
        if p.is_file() {
            paths.push(p);
        }
    }
    if let Some(launch) = &game.launch
        && let crate::model::ActionTarget::Command { args, .. } = &launch.target
    {
        for arg in args {
            let p = PathBuf::from(arg);
            if p.is_file() && !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    paths
}

fn console_hints(game: &LibraryGame) -> Vec<u32> {
    let mut out = Vec::new();
    for hint in [game.store.as_str(), game.client.as_str(), game.source.as_str()] {
        for &id in consoles::for_name(hint) {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

pub(super) fn is_candidate(game: &LibraryGame) -> bool {
    !PC_STORES.contains(&game.store.as_str())
        || !console_hints(game).is_empty()
        || !rom_paths(game).is_empty()
}

pub(super) fn refresh(
    game: &LibraryGame,
    data_dir: &Path,
    cache_root: &Path,
    stats: &mut PlayerStats,
) -> bool {
    if !is_candidate(game) {
        return false;
    }
    let Some(account) = retroachievements::load_account(data_dir) else {
        return false;
    };
    let roms = rom_paths(game);
    let hints = console_hints(game);
    if roms.is_empty() && hints.is_empty() {
        return false;
    }
    let ra_cache = cache_root.join("retroachievements");
    match retroachievements::resolve_and_fetch(
        &ra_cache,
        api::BASE,
        &account,
        &roms,
        &hints,
        &game.title,
    ) {
        Ok(Some(fetched)) => {
            *stats = fetched;
            true
        }
        _ => false,
    }
}
