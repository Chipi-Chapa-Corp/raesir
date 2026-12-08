use crate::{discovery, model::*};
use std::{collections::BTreeMap, path::Path};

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
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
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
    title
        .split_whitespace()
        .map(|word| {
            let word = word
                .chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>();
            match word.as_str() {
                "i" => "1".into(),
                "ii" => "2".into(),
                "iii" => "3".into(),
                "iv" => "4".into(),
                "v" => "5".into(),
                "vi" => "6".into(),
                "vii" => "7".into(),
                "viii" => "8".into(),
                "ix" => "9".into(),
                "x" => "10".into(),
                _ => word,
            }
        })
        .collect()
}

/// Also recognize old snapshots that predate Steam's explicit demo metadata.
pub fn demo_title(title: &str) -> bool {
    let words: Vec<_> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    words
        .last()
        .is_some_and(|w| matches!(w.as_str(), "demo" | "playtest" | "trial"))
        || words.ends_with(&["demo".into(), "version".into()])
        || words.ends_with(&["trial".into(), "version".into()])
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
    let mut result = Vec::new();
    let native_epic = cfg!(windows) || discovery::desktop_command("epic").is_some();
    let legendary = crate::epic_online::binary();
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
        item.cover = Some(steam_cover(&id, &report.libraries));
        item.store_page = Some(url(
            "Steam",
            format!("https://store.steampowered.com/app/{id}/"),
        ));
        if local(&item.installations) {
            item.launch = Some(url("Steam", format!("steam://rungameid/{id}")));
        }
        result.push(item);
    }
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
            let os = report
                .epic
                .sources
                .iter()
                .find(|s| s.path == *source)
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
                    && report.epic.sources.iter().any(|s| {
                        s.path == i.library
                            && s.local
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

fn steam_cover(id: &str, libraries: &[Source]) -> String {
    for name in ["library_600x900.jpg", "library_capsule.jpg"] {
        for source in libraries {
            let library = Path::new(&source.path);
            let root = if library.file_name().is_some_and(|n| n == "steamapps") {
                library.parent().unwrap_or(library)
            } else {
                library
            };
            let cache = root.join("appcache/librarycache");
            for path in [
                cache.join(format!("{id}_{name}")),
                cache.join(id).join(name),
            ] {
                if path.is_file() {
                    return path.to_string_lossy().into_owned();
                }
            }
            if let Some(path) = std::fs::read_dir(cache.join(id))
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
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg")
}

pub fn merge(games: &mut Vec<LibraryGame>, incoming: LibraryGame) {
    if let Some(existing) = games.iter_mut().find(|g| g.key == incoming.key) {
        for os in incoming.client_os {
            add_os(&mut existing.client_os, os);
        }
        let mut seen: std::collections::BTreeSet<_> = existing
            .installations
            .iter()
            .map(|i| (i.path.clone(), format!("{:?}", i.os)))
            .collect();
        existing.installations.extend(
            incoming
                .installations
                .into_iter()
                .filter(|i| seen.insert((i.path.clone(), format!("{:?}", i.os)))),
        );
        existing.xbox_console_only = (existing.xbox_console_only || incoming.xbox_console_only)
            && existing.installations.is_empty();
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
    for game in &mut report.catalog {
        if !game.client_os.is_empty() {
            continue;
        }
        for install in &game.installations {
            add_os(&mut game.client_os, install.os);
        }
        if let Some(current) = core.iter().find(|g| g.key == game.key) {
            for os in &current.client_os {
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
}
