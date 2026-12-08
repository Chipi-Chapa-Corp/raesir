use super::*;
use crate::{catalog, discovery, epic, gog};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

pub fn scan(scan: &mut Scan<'_>, data_dir: Option<&Path>, custom_gogdl: Option<&Path>) {
    let gogdl_bin = data_dir.and_then(|d| gog::find_gogdl(d, custom_gogdl));
    if let Some(data_dir) = data_dir {
        scan_raesir_gog(scan, data_dir, gogdl_bin.as_deref());
    }
    scan_heroic_gog(scan);
}

fn scan_raesir_gog(scan: &mut Scan<'_>, data_dir: &Path, gogdl_bin: Option<&Path>) {
    let library_path = gog::library_file(data_dir);
    let installed_path = gog::installed_file(data_dir);
    let source = epic::key(&library_path);
    if library_path.exists() {
        scan.verified.insert(source.clone());
    }
    if installed_path.exists() {
        scan.verified.insert(epic::key(&installed_path));
    }

    let library = gog::load_library(data_dir);
    let installed_list = gog::load_installed(data_dir);
    let installed_by_id: HashMap<&str, &gog::GogInstalled> = installed_list
        .iter()
        .map(|i| (i.app_name.as_str(), i))
        .collect();

    let mut seen = BTreeSet::new();
    for entry in &library {
        seen.insert(entry.app_name.clone());
        let installed = installed_by_id.get(entry.app_name.as_str()).copied();
        let game = build_game(
            data_dir,
            entry,
            installed,
            gogdl_bin,
            &source,
            &scan.prefixes,
        );
        catalog::merge(&mut scan.games, game);
    }

    for installed in &installed_list {
        if !seen.insert(installed.app_name.clone()) {
            continue;
        }
        let title = gog::read_game_info(Path::new(&installed.install_path), &installed.app_name)
            .map(|info| info.name)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| installed.app_name.clone());
        let entry = gog::GogLibraryEntry {
            app_name: installed.app_name.clone(),
            title,
            is_linux_native: installed.platform.eq_ignore_ascii_case("linux"),
            is_windows: installed.platform.eq_ignore_ascii_case("windows"),
            ..Default::default()
        };
        let game = build_game(
            data_dir,
            &entry,
            Some(installed),
            gogdl_bin,
            &epic::key(&installed_path),
            &scan.prefixes,
        );
        catalog::merge(&mut scan.games, game);
    }
}

fn build_game(
    data_dir: &Path,
    entry: &gog::GogLibraryEntry,
    installed: Option<&gog::GogInstalled>,
    gogdl_bin: Option<&Path>,
    source: &str,
    prefixes: &[Location],
) -> LibraryGame {
    let mut installations = Vec::new();
    let mut launch = None;
    let mut uninstall = None;

    if let Some(inst) = installed {
        let install_path = PathBuf::from(&inst.install_path);
        let os = if inst.platform.eq_ignore_ascii_case("linux") {
            Os::Linux
        } else if cfg!(windows) || inst.platform.eq_ignore_ascii_case("windows") {
            Os::host()
        } else {
            Os::host()
        };
        let installation = catalog::install(source, inst.install_path.clone(), os, true);
        let is_local = catalog::local(std::slice::from_ref(&installation));
        installations.push(installation);

        if is_local {
            launch = build_launch_action(
                &install_path,
                &entry.app_name,
                Some(inst.platform.as_str()),
                prefixes,
            );
            if !inst.from_galaxy {
                uninstall = Some(catalog::command(
                    "GOG",
                    "raesir-gog-uninstall".into(),
                    vec![entry.app_name.clone()],
                ));
            }
        }
    }

    let mut game = catalog::entry("gog", &entry.app_name, &entry.title, installations, source);
    game.in_library = true;
    game.client = "GOG".into();
    catalog::add_os(&mut game.client_os, Os::host());
    game.cover = entry.cover.clone();
    game.store_page = Some(catalog::url(
        "GOG",
        entry.store_url.clone().unwrap_or_else(|| {
            format!(
                "https://www.gog.com/en/games?query={}",
                catalog::encode(&entry.title)
            )
        }),
    ));
    game.launch = launch;
    game.uninstall = uninstall;

    if !catalog::local(&game.installations)
        && gog::is_logged_in(data_dir)
        && let Some(bin) = gogdl_bin
    {
        let platform = if cfg!(target_os = "linux") && entry.is_linux_native {
            "linux"
        } else {
            "windows"
        };
        let target_dir = gog::default_install_dir(data_dir);
        let support = gog::tools::support_dir(&gog::gogdl_config_dir(data_dir), &entry.app_name);
        let mut args = vec![
            "--auth-config-path".into(),
            gog::auth_file(data_dir).to_string_lossy().into_owned(),
        ];
        args.extend(gog::download_args(
            "download",
            &entry.app_name,
            platform,
            &target_dir,
            &support,
            "en-US",
            &[],
        ));
        let mut action = catalog::command("GOG", bin.to_string_lossy().into_owned(), args);
        if let ActionTarget::Command { env, .. } = &mut action.target {
            *env = gog::prepare_install_env(data_dir);
        }
        game.install = Some(action);
    }

    game
}

fn build_launch_action(
    install_path: &Path,
    app_name: &str,
    platform: Option<&str>,
    prefixes: &[Location],
) -> Option<GameAction> {
    let (exe, args, cwd) = gog::resolve_launch_executable(install_path, app_name)?;
    let is_windows = gog::is_windows_build(install_path, app_name, platform);
    if cfg!(windows) || !is_windows {
        let mut action = catalog::command("GOG", exe.to_string_lossy().into_owned(), args);
        if let ActionTarget::Command { cwd: working, .. } = &mut action.target {
            *working = cwd.map(|p| p.to_string_lossy().into_owned());
        }
        return Some(action);
    }
    // Windows GOG build on Linux: find matching prefix or default Wine runner.
    if let Some(prefix) = prefixes
        .iter()
        .find(|p| p.local && install_path.starts_with(&p.path))
        && let Some(action) = crate::runtime::wine(prefix, &exe, args.clone())
    {
        return Some(action);
    }
    let wine = discovery::program("umu-run").or_else(|| discovery::program("wine"))?;
    let mut cmd_args = vec![exe.to_string_lossy().into_owned()];
    cmd_args.extend(args);
    let mut action = catalog::command("GOG", wine, cmd_args);
    if let ActionTarget::Command { cwd: working, .. } = &mut action.target {
        *working = cwd.map(|p| p.to_string_lossy().into_owned());
    }
    Some(action)
}

fn scan_heroic_gog(scan: &mut Scan<'_>) {
    for home in scan.homes.clone() {
        for suffix in [
            ".config/heroic",
            ".var/app/com.heroicgameslauncher.hgl/config/heroic",
            "AppData/Roaming/heroic",
        ] {
            let root = home.path.join(suffix);
            let installed_path = root.join("gog_store/installed.json");
            let mut installed_map: HashMap<String, (String, String)> = HashMap::new();
            if let Ok(data) = discovery::json(&installed_path) {
                scan.verified.insert(epic::key(&installed_path));
                for row in data
                    .get("installed")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                {
                    let Some(id) = gog::id_text(row.get("appName")) else {
                        continue;
                    };
                    let Some(path) = text(row, "install_path") else {
                        continue;
                    };
                    let platform = text(row, "platform").unwrap_or("windows").to_owned();
                    installed_map.insert(id, (path.to_owned(), platform));
                }
            }
            let lib_path = root.join("store_cache/gog_library.json");
            if let Ok(data) = discovery::json(&lib_path) {
                scan.verified.insert(epic::key(&lib_path));
                for row in data
                    .get("games")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                {
                    let Some(id) = gog::id_text(row.get("app_name")) else {
                        continue;
                    };
                    let title = text(row, "title").unwrap_or(&id);
                    let mut installations = Vec::new();
                    if let Some((install_path, _)) = installed_map.get(&id) {
                        installations.push(catalog::install(
                            &epic::key(&installed_path),
                            install_path.clone(),
                            home.os,
                            true,
                        ));
                    }
                    let mut game =
                        catalog::entry("gog", &id, title, installations, &epic::key(&lib_path));
                    game.in_library = true;
                    game.client = "Heroic".into();
                    catalog::add_os(&mut game.client_os, home.os);
                    game.cover = image(row);
                    if let Some(url) = text(row, "store_url") {
                        game.store_page = Some(catalog::url("GOG", url.to_owned()));
                    }
                    if home.local && catalog::local(&game.installations) {
                        game.launch = Some(catalog::url(
                            "Heroic",
                            format!("heroic://launch/gog/{}", catalog::encode(&id)),
                        ));
                    }
                    catalog::merge(&mut scan.games, game);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scans_raesir_gog_library_and_installed_games() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let game_dir = dir.path().join("Games/Witcher");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("start.sh"), "#!/bin/sh\n").unwrap();
        gog::save_account(
            &data,
            &gog::Account {
                user_id: "42".into(),
                username: "geralt".into(),
                avatar_url: String::new(),
            },
        )
        .unwrap();
        fs::write(
            gog::auth_file(&data),
            r#"{"46899977096215655":{"access_token":"t","user_id":"42"}}"#,
        )
        .unwrap();
        crate::storage::write_json(
            &gog::library_file(&data),
            &vec![
                gog::GogLibraryEntry {
                    app_name: "1207658924".into(),
                    title: "The Witcher".into(),
                    cover: Some("https://images.gog.com/witcher.jpg".into()),
                    is_linux_native: true,
                    is_windows: true,
                    ..Default::default()
                },
                gog::GogLibraryEntry {
                    app_name: "2000".into(),
                    title: "Cyberpunk 2077".into(),
                    is_windows: true,
                    ..Default::default()
                },
            ],
        )
        .unwrap();
        gog::upsert_installed(
            &data,
            gog::GogInstalled {
                app_name: "1207658924".into(),
                platform: "linux".into(),
                install_path: game_dir.to_string_lossy().into_owned(),
                ..Default::default()
            },
        )
        .unwrap();
        let fake_gogdl = dir.path().join("gogdl");
        fs::write(&fake_gogdl, "#!/bin/sh\n").unwrap();

        let report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        let mut scan_ctx = Scan {
            report: &report,
            homes: vec![],
            prefixes: vec![],
            roots: vec![],
            games: vec![],
            verified: BTreeSet::new(),
            warnings: vec![],
        };
        scan(&mut scan_ctx, Some(&data), Some(&fake_gogdl));
        assert_eq!(scan_ctx.games.len(), 2);
        let witcher = scan_ctx
            .games
            .iter()
            .find(|g| g.key == "gog:1207658924")
            .unwrap();
        assert!(witcher.in_library);
        assert!(witcher.launch.is_some());
        assert!(witcher.uninstall.is_some());
        assert!(witcher.install.is_none());

        let cp = scan_ctx.games.iter().find(|g| g.key == "gog:2000").unwrap();
        assert!(cp.in_library);
        assert!(cp.install.is_some());
        assert!(crate::actions::can_install(cp));
    }
}
