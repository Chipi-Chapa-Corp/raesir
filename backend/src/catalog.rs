use crate::{discovery, model::*};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

pub fn client_label(client: &str) -> &str {
    match client {
        "Ferestre" => "Xbox",
        _ => client,
    }
}

pub fn url(client: &str, url: String) -> GameAction {
    GameAction {
        client: client.into(),
        target: ActionTarget::Url { url },
        note: None,
    }
}
pub fn command(client: &str, program: String, args: Vec<String>) -> GameAction {
    GameAction {
        client: client.into(),
        target: ActionTarget::Command {
            program,
            args,
            env: BTreeMap::new(),
            cwd: None,
        },
        note: None,
    }
}
pub fn encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}
pub fn local(installs: &[Installation]) -> bool {
    installs
        .iter()
        .any(|i| i.os == Os::host() && ["installed", "external"].contains(&i.state.as_str()))
}

pub(crate) fn remove_host_mount_aliases(games: &mut [LibraryGame]) {
    for game in games.iter_mut().filter(|game| game.installations.len() > 1) {
        let originals: Vec<_> = game
            .installations
            .iter()
            .filter(|install| !install.path.starts_with("/run/host/"))
            .map(|install| (install.path.clone(), install.os))
            .collect();
        game.installations.retain(|install| {
            crate::platform::host_mount_alias(&install.path).is_none_or(|original| {
                !originals
                    .iter()
                    .any(|(path, os)| path == original && *os == install.os)
            })
        });
    }
}

/// Normalize storefront spelling without stripping sequel or edition names.
pub fn title_key(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for word in title.split_whitespace() {
        let start = out.len();
        for ch in word.chars() {
            if ch.is_alphanumeric() {
                if ch.is_ascii() {
                    out.push(ch.to_ascii_lowercase());
                } else {
                    out.extend(ch.to_lowercase());
                }
            }
        }
        let replacement = match &out[start..] {
            "i" => Some("1"),
            "ii" => Some("2"),
            "iii" => Some("3"),
            "iv" => Some("4"),
            "v" => Some("5"),
            "vi" => Some("6"),
            "vii" => Some("7"),
            "viii" => Some("8"),
            "ix" => Some("9"),
            "x" => Some("10"),
            _ => None,
        };
        if let Some(digit) = replacement {
            out.truncate(start);
            out.push_str(digit);
        }
    }
    out
}

/// Also recognize old snapshots that predate Steam's explicit demo metadata.
pub fn demo_title(title: &str) -> bool {
    let mut words = title
        .rsplit(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty());
    let Some(last) = words.next() else {
        return false;
    };
    if last.eq_ignore_ascii_case("demo")
        || last.eq_ignore_ascii_case("playtest")
        || last.eq_ignore_ascii_case("trial")
    {
        return true;
    }
    last.eq_ignore_ascii_case("version")
        && words
            .next()
            .is_some_and(|prev| prev.eq_ignore_ascii_case("demo") || prev.eq_ignore_ascii_case("trial"))
}
pub fn entry(
    store: &str,
    id: &str,
    title: &str,
    installs: Vec<Installation>,
    source: &str,
) -> LibraryGame {
    let mut client_os = Vec::new();
    for install in &installs {
        add_os(&mut client_os, install.os);
    }
    LibraryGame {
        key: format!("{store}:{id}"),
        store: store.into(),
        id: id.into(),
        title: title.into(),
        in_library: false,
        game_pass: false,
        game_pass_only: false,
        is_demo: demo_title(title),
        installations: installs,
        client: store.into(),
        client_os,
        xbox_console_only: false,
        ferestre_unsupported_package: false,
        ferestre_pc_package: false,
        ferestre_test: None,
        cover: None,
        launch: None,
        library: None,
        install: None,
        store_page: None,
        uninstall: None,
        source: source.into(),
        is_game: None,
        mods: None,
        modded_launch: false,
        steam_play_history: None,
        metadata_steam_appid: None,
        metadata_launchbox_url: None,
    }
}

pub fn from_report(report: &Report) -> Vec<LibraryGame> {
    let mut result = Vec::with_capacity(
        report.games.len() + report.epic.games.len() + report.ea.games.len(),
    );
    let native_epic = cfg!(windows) || discovery::desktop_command("epic").is_some();
    let legendary = crate::epic_online::binary();
    let cover_index = (!report.games.is_empty()).then(|| SteamCoverIndex::new(&report.libraries));
    for game in &report.games {
        let id = game.appid.to_string();
        let mut item = entry(
            "steam",
            &id,
            &game.title,
            game.installations.clone(),
            "steam",
        );
        item.in_library = game.owned;
        item.is_demo |= game.is_demo;
        if game.owned {
            add_os(&mut item.client_os, report.host_os);
        }
        item.client = "Steam".into();
        item.cover = Some(
            cover_index
                .as_ref()
                .map_or_else(|| steam_cover_fallback(&id), |idx| idx.lookup(&id)),
        );
        item.store_page = Some(url(
            "Steam",
            format!("https://store.steampowered.com/app/{id}/"),
        ));
        if local(&item.installations) {
            item.launch = Some(url("Steam", format!("steam://rungameid/{id}")));
        }
        result.push(item);
    }
    let epic_sources: HashMap<&str, &EpicSource> = report
        .epic
        .sources
        .iter()
        .map(|s| (s.path.as_str(), s))
        .collect();
    for game in &report.epic.games {
        let mut item = entry(
            "epic",
            &game.app_name,
            &game.title,
            game.installations.clone(),
            "epic",
        );
        item.in_library = !game.library_sources.is_empty();
        for source in &game.library_sources {
            let os = epic_sources
                .get(source.as_str())
                .map(|s| s.os)
                .unwrap_or_else(|| source_os(source, report.host_os, &report.volumes));
            add_os(&mut item.client_os, os);
        }
        item.client = "Epic".into();
        item.store_page = Some(url(
            "Epic",
            format!(
                "https://store.epicgames.com/browse?q={}",
                encode(&game.title)
            ),
        ));
        let heroic = game
            .installations
            .iter()
            .any(|i| i.library.to_lowercase().contains("heroic"));
        let profile = report.epic.sources.iter().find(|s| {
            s.kind == "legendary"
                && s.local
                && game
                    .installations
                    .iter()
                    .any(|i| i.os == Os::host() && i.library == s.path)
        });
        let native_install = native_epic
            && game.installations.iter().any(|i| {
                local(std::slice::from_ref(i))
                    && epic_sources.get(i.library.as_str()).is_some_and(|s| {
                        s.local
                            && matches!(s.kind.as_str(), "egl_manifests" | "egl_item" | "egl_dat")
                    })
            });
        if local(&item.installations) {
            if heroic {
                item.client = "Heroic".into();
                item.launch = Some(url(
                    "Heroic",
                    format!("heroic://launch/legendary/{}", encode(&game.app_name)),
                ));
            } else if native_install {
                let app = game
                    .native_app
                    .clone()
                    .unwrap_or_else(|| encode(&game.app_name));
                item.launch = Some(url(
                    "Epic",
                    format!("com.epicgames.launcher://apps/{app}?action=launch&silent=true"),
                ));
            } else if let (Some(program), Some(profile)) = (&legendary, profile) {
                let mut action = command(
                    "Legendary",
                    program.to_string_lossy().into(),
                    vec!["launch".into(), "--".into(), game.app_name.clone()],
                );
                if let ActionTarget::Command { env, .. } = &mut action.target {
                    env.insert("LEGENDARY_CONFIG_PATH".into(), profile.path.clone());
                }
                item.client = "Legendary".into();
                item.launch = Some(action);
            }
            if item.uninstall.is_none()
                && let (Some(program), Some(profile)) = (&legendary, profile)
            {
                let mut action = command(
                    "Legendary",
                    program.to_string_lossy().into(),
                    vec![
                        "-y".into(),
                        "uninstall".into(),
                        "--".into(),
                        game.app_name.clone(),
                    ],
                );
                if let ActionTarget::Command { env, .. } = &mut action.target {
                    env.insert("LEGENDARY_CONFIG_PATH".into(), profile.path.clone());
                }
                item.uninstall = Some(action);
            }
        }
        result.push(item);
    }
    for game in &report.ea.games {
        let mut item = entry(
            "ea",
            &game.id,
            &game.title,
            game.installations.clone(),
            "ea",
        );
        item.in_library = !game.library_sources.is_empty();
        for source in &game.library_sources {
            add_os(
                &mut item.client_os,
                source_os(source, report.host_os, &report.volumes),
            );
        }
        item.client = "EA app".into();
        let launch_url = format!(
            "origin2://game/launch?offerIds={}&autoDownload=0",
            encode(&game.aliases.join(","))
        );
        item.store_page = Some(url(
            "EA",
            format!("https://www.ea.com/search?search={}", encode(&game.title)),
        ));
        if cfg!(windows) && local(&item.installations) {
            item.launch = Some(url("EA app", launch_url));
        }
        result.push(item);
    }
    result
}

struct SteamLibraryCache {
    dir: PathBuf,
    flat_600x900: HashMap<String, PathBuf>,
    flat_capsule: HashMap<String, PathBuf>,
    id_dirs: HashSet<String>,
}

struct SteamCoverIndex {
    caches: Vec<SteamLibraryCache>,
}

impl SteamCoverIndex {
    fn new(libraries: &[Source]) -> Self {
        let mut seen = HashSet::new();
        let mut caches = Vec::new();
        for source in libraries {
            let library = Path::new(&source.path);
            let root = if library.file_name().is_some_and(|n| n == "steamapps") {
                library.parent().unwrap_or(library)
            } else {
                library
            };
            let dir = root.join("appcache/librarycache");
            if !seen.insert(dir.clone()) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut flat_600x900 = HashMap::new();
            let mut flat_capsule = HashMap::new();
            let mut id_dirs = HashSet::new();
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                let path = entry.path();
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if let Some(id) = name.strip_suffix("_library_600x900.jpg") {
                    if ft.is_file() || (ft.is_symlink() && path.is_file()) {
                        flat_600x900.insert(id.to_owned(), path);
                    }
                } else if let Some(id) = name.strip_suffix("_library_capsule.jpg") {
                    if ft.is_file() || (ft.is_symlink() && path.is_file()) {
                        flat_capsule.insert(id.to_owned(), path);
                    }
                } else if name.bytes().all(|b| b.is_ascii_digit())
                    && (ft.is_dir() || (ft.is_symlink() && path.is_dir()))
                {
                    id_dirs.insert(name.to_owned());
                }
            }
            caches.push(SteamLibraryCache {
                dir,
                flat_600x900,
                flat_capsule,
                id_dirs,
            });
        }
        Self { caches }
    }

    fn lookup(&self, id: &str) -> String {
        for (name, flat_index) in [
            ("library_600x900.jpg", true),
            ("library_capsule.jpg", false),
        ] {
            for cache in &self.caches {
                let flat = if flat_index {
                    &cache.flat_600x900
                } else {
                    &cache.flat_capsule
                };
                if let Some(path) = flat.get(id) {
                    return path.to_string_lossy().into_owned();
                }
                if !cache.id_dirs.contains(id) {
                    continue;
                }
                let id_dir = cache.dir.join(id);
                let direct = id_dir.join(name);
                if direct.is_file() {
                    return direct.to_string_lossy().into_owned();
                }
                if let Some(path) = std::fs::read_dir(&id_dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path().join(name))
                    .filter(|path| path.is_file())
                    .min()
                {
                    return path.to_string_lossy().into_owned();
                }
            }
        }
        steam_cover_fallback(id)
    }
}

fn steam_cover_fallback(id: &str) -> String {
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg")
}

#[cfg(test)]
fn steam_cover(id: &str, libraries: &[Source]) -> String {
    SteamCoverIndex::new(libraries).lookup(id)
}

pub(crate) fn merge_into(existing: &mut LibraryGame, incoming: LibraryGame) {
    for os in incoming.client_os {
        add_os(&mut existing.client_os, os);
    }
    if !incoming.installations.is_empty() {
        if existing.installations.is_empty() {
            existing.installations = incoming.installations;
        } else if existing.installations.len() + incoming.installations.len() <= 8 {
            for install in incoming.installations {
                if !existing
                    .installations
                    .iter()
                    .any(|e| e.os == install.os && e.path == install.path)
                {
                    existing.installations.push(install);
                }
            }
        } else {
            let mut seen: HashSet<_> = existing
                .installations
                .iter()
                .map(|i| (i.path.clone(), i.os))
                .collect();
            existing
                .installations
                .extend(incoming.installations.into_iter().filter(|i| {
                    seen.insert((i.path.clone(), i.os))
                }));
        }
    }
    existing.xbox_console_only =
        (existing.xbox_console_only || incoming.xbox_console_only) && existing.installations.is_empty();
    existing.in_library |= incoming.in_library;
    existing.game_pass |= incoming.game_pass;
    existing.game_pass_only |= incoming.game_pass_only;
    existing.is_demo |= incoming.is_demo;
    existing.is_game = match (existing.is_game, incoming.is_game) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), _) | (_, Some(true)) => Some(true),
        _ => None,
    };
    if incoming.cover.is_some() {
        existing.cover = incoming.cover;
    }
    if incoming.store_page.is_some() {
        existing.store_page = incoming.store_page;
    }
    if incoming.launch.is_some() {
        existing.launch = incoming.launch;
        existing.client = incoming.client;
    }
    if incoming.uninstall.is_some() {
        existing.uninstall = incoming.uninstall;
    }
    if incoming.install.is_some() {
        existing.install = incoming.install;
    }
    if incoming.library.is_some() {
        existing.library = incoming.library;
    }
    if (existing.title == existing.id || incoming.in_library) && incoming.title != incoming.id {
        existing.title = incoming.title;
    }
}

pub fn merge(games: &mut Vec<LibraryGame>, incoming: LibraryGame) {
    if let Some(existing) = games.iter_mut().find(|g| g.key == incoming.key) {
        merge_into(existing, incoming);
    } else {
        games.push(incoming);
    }
}

pub fn add_os(systems: &mut Vec<Os>, os: Os) {
    if os != Os::Unknown && !systems.contains(&os) {
        systems.push(os);
    }
}

fn source_os(source: &str, host: Os, volumes: &[Volume]) -> Os {
    let path = source.replace('\\', "/").to_lowercase();
    if [
        "/drive_c/",
        "/lutris/",
        "/ferestre/",
        "/xodus",
        "/.config/",
        "/.local/",
        "/.var/app/",
    ]
    .iter()
    .any(|part| path.contains(part))
    {
        return Os::Linux;
    }
    if path.contains("/appdata/")
        || path.as_bytes().get(1) == Some(&b':')
        || path.starts_with("windows:")
    {
        return Os::Windows;
    }
    volumes
        .iter()
        .filter(|v| v.os != Os::Unknown)
        .flat_map(|v| v.mountpoints.iter().map(move |point| (point, v.os)))
        .filter(|(point, _)| Path::new(source).starts_with(point))
        .max_by_key(|(point, _)| point.len())
        .map(|(_, os)| os)
        .unwrap_or(host)
}

pub fn hydrate_os(report: &mut Report) {
    if report.catalog.iter().all(|game| !game.client_os.is_empty()) {
        return;
    }
    let core = from_report(report);
    let core_os: HashMap<&str, &[Os]> = core
        .iter()
        .map(|g| (g.key.as_str(), g.client_os.as_slice()))
        .collect();
    for game in &mut report.catalog {
        if !game.client_os.is_empty() {
            continue;
        }
        for install in &game.installations {
            add_os(&mut game.client_os, install.os);
        }
        if let Some(systems) = core_os.get(game.key.as_str()) {
            for os in *systems {
                add_os(&mut game.client_os, *os);
            }
        } else if !game.source.is_empty() {
            add_os(
                &mut game.client_os,
                source_os(&game.source, report.host_os, &report.volumes),
            );
        }
    }
}

pub fn visible(game: &LibraryGame) -> bool {
    !game.xbox_console_only && valid_listing(game)
}

pub(crate) fn valid_listing(game: &LibraryGame) -> bool {
    if game.is_game == Some(false) {
        return false;
    }
    // Older Ubisoft snapshots included products without checking launch metadata.
    !(game.store == "ubisoft"
        && (game.source.ends_with("/configurations") || game.source.ends_with("\\configurations"))
        && game.is_game.is_none()
        && game.installations.is_empty())
}

/// Recompute supported actions, including for snapshots with old client handoffs.
pub fn hydrate_install_actions(report: &mut Report) {
    let epic_installs: Vec<_> = report
        .catalog
        .iter()
        .filter_map(|game| {
            if game.store != "epic" || !game.client_os.contains(&Os::host()) {
                return None;
            }
            let request = crate::downloads::install_request(report, game)?;
            let mut action = command("Legendary", request.program, request.args);
            if let ActionTarget::Command { env, .. } = &mut action.target {
                *env = request.env;
            }
            Some((game.key.clone(), action))
        })
        .collect();
    let mut epic_installs: std::collections::HashMap<_, _> = epic_installs.into_iter().collect();
    for game in &mut report.catalog {
        if game.store == "epic" {
            game.install = epic_installs.remove(&game.key);
        } else if game.store == "epic_v2" {
            if game.install.is_none()
                && !local(&game.installations)
                && game.in_library
                && game.client_os.contains(&Os::host())
                && let Some(library) = &game.library
                && library.client == "Epic v2"
                && matches!(library.target, ActionTarget::Command { .. })
            {
                game.install = Some(library.clone());
            }
            if !crate::actions::can_install(game) {
                game.install = None;
            }
        } else if game.store == "gog" {
            if !crate::actions::can_install(game) {
                game.install = None;
            }
        } else if game.store != "xbox" || !crate::actions::can_install(game) {
            game.install = None;
        }
        if !crate::actions::background_uninstall(game) {
            game.uninstall = None;
        }
    }
}

pub fn install(source: &str, path: String, os: Os, complete: bool) -> Installation {
    let state = if Path::new(&path).is_dir() {
        if complete { "installed" } else { "incomplete" }
    } else {
        "unavailable"
    };
    Installation {
        library: source.into(),
        path,
        os,
        state: state.into(),
        last_seen: crate::util::unix_now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_steam_dialog_actions_are_cleared_before_capability_detection() {
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        let mut game = entry("steam", "42", "Game", vec![], "steam");
        game.in_library = true;
        game.client_os.push(Os::host());
        game.install = Some(url("Steam", "steam://install/42".into()));
        game.uninstall = Some(url("Steam", "steam://uninstall/42".into()));
        report.catalog.push(game);
        hydrate_install_actions(&mut report);
        assert!(report.catalog[0].install.is_none());
        assert!(report.catalog[0].uninstall.is_none());
    }

    #[test]
    fn hydrate_install_actions_preserves_and_restores_epic_v2_installs() {
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        let mut game = entry("epic_v2", "Samorost3", "Samorost 3", vec![], "epic_v2");
        game.in_library = true;
        game.client = "Epic v2".into();
        game.client_os.push(Os::host());
        let action = command(
            "Epic v2",
            "/fixture/EpicGamesLauncher.AppImage".into(),
            vec!["com.epicgames.launcher://apps/ns%3Aitem%3ASamorost3?action=installer".into()],
        );
        game.library = Some(action.clone());
        report.catalog.push(game);
        hydrate_install_actions(&mut report);
        assert_eq!(
            report.catalog[0].install.as_ref().map(|a| a.client.as_str()),
            Some("Epic v2")
        );
        assert!(crate::actions::can_install(&report.catalog[0]));
    }

    #[test]
    fn steam_cover_reads_hashed_and_legacy_library_cache() {
        let dir = tempfile::tempdir().unwrap();
        let libraries = vec![Source {
            path: dir.path().join("steamapps").to_string_lossy().into_owned(),
            os: Os::Linux,
        }];
        let cache = dir.path().join("appcache/librarycache");
        let portrait = cache.join("3527290/asset-hash/library_600x900.jpg");
        std::fs::create_dir_all(portrait.parent().unwrap()).unwrap();
        let capsule = portrait.with_file_name("library_capsule.jpg");
        std::fs::write(&capsule, b"capsule").unwrap();
        assert_eq!(
            steam_cover("3527290", &libraries),
            capsule.to_string_lossy()
        );
        std::fs::write(&portrait, b"portrait").unwrap();
        assert_eq!(
            steam_cover("3527290", &libraries),
            portrait.to_string_lossy()
        );
        let legacy = cache.join("3527290_library_600x900.jpg");
        std::fs::write(&legacy, b"portrait").unwrap();
        assert_eq!(steam_cover("3527290", &libraries), legacy.to_string_lossy());
        assert!(steam_cover("42", &libraries).starts_with("https://"));
    }

    #[test]
    fn cached_uninstalled_libraries_keep_their_client_os_and_merge_across_systems() {
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        report.host_os = Os::Linux;
        report.catalog.push(entry(
            "ubisoft",
            "42",
            "Game",
            vec![],
            "/mounted/Windows/Users/user/AppData/Local/Ubisoft/configurations",
        ));
        hydrate_os(&mut report);
        assert_eq!(report.catalog[0].client_os, vec![Os::Windows]);
        let mut linux = entry(
            "ubisoft",
            "42",
            "Game",
            vec![],
            "/home/user/Games/prefix/drive_c/users/user/AppData/Local/Ubisoft/configurations",
        );
        linux
            .client_os
            .push(source_os(&linux.source, report.host_os, &report.volumes));
        merge(&mut report.catalog, linux.clone());
        merge(&mut report.catalog, linux);
        assert_eq!(report.catalog.len(), 1);
        assert_eq!(report.catalog[0].client_os, vec![Os::Windows, Os::Linux]);
        assert!(report.catalog[0].installations.is_empty());
    }

    #[test]
    fn owned_steam_and_foreign_epic_libraries_have_provenance_without_installs() {
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        report.host_os = Os::Linux;
        report.games.push(Game {
            appid: 42,
            title: "Steam game".into(),
            owned: true,
            is_demo: false,
            installations: vec![],
        });
        report.epic.sources.push(EpicSource {
            path: "foreign-profile".into(),
            kind: "heroic_cache".into(),
            os: Os::Windows,
            local: false,
            drive_c: None,
        });
        report.epic.games.push(EpicGame {
            app_name: "epic-game".into(),
            title: "Epic game".into(),
            native_app: None,
            library_sources: vec!["foreign-profile".into()],
            installations: vec![],
        });
        let games = from_report(&report);
        assert_eq!(
            games.iter().find(|g| g.store == "steam").unwrap().client_os,
            vec![Os::Linux]
        );
        assert_eq!(
            games.iter().find(|g| g.store == "epic").unwrap().client_os,
            vec![Os::Windows]
        );
    }

    #[test]
    fn title_key_demo_title_and_encode_handle_edge_cases() {
        assert_eq!(title_key("The Witcher III: Wild Hunt"), "thewitcher3wildhunt");
        assert_eq!(title_key("Final Fantasy X"), "finalfantasy10");
        assert_eq!(title_key("Café II"), "café2");
        assert!(demo_title("Half-Life 2 Demo"));
        assert!(demo_title("Half-Life 2: Demo Version"));
        assert!(demo_title("Game (Trial Version)"));
        assert!(demo_title("Deadlock Playtest"));
        assert!(!demo_title("Demo Game"));
        assert!(!demo_title("Version"));
        assert_eq!(encode("a-b_c.d~e f/g"), "a-b_c.d~e%20f%2Fg");
    }
}
