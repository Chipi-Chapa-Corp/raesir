use crate::{
    catalog,
    discovery::{self, Location},
    model::*,
    platform, steam,
};
use std::path::{Path, PathBuf};

pub fn wine(prefix: &Location, exe: &Path, args: Vec<String>) -> Option<GameAction> {
    if !prefix.local || !exe.is_file() {
        return None;
    }
    let mut program = discovery::program("wine");
    let mut proton = None;
    let mut steam_root = None;
    let mut steam_apps = None;
    if prefix.client == "Proton"
        && let Some(apps) = prefix
            .path
            .ancestors()
            .find(|p| p.file_name().is_some_and(|s| s == "steamapps"))
    {
        steam_apps = Some(apps.to_path_buf());
        steam_root = steam_client_root(apps);
        proton = remembered_proton(&prefix.path).or_else(|| {
            discovery::children(&apps.join("common"))
                .into_iter()
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("Proton"))
                })
                .map(|p| p.join("proton"))
                .find(|p| p.is_file())
        });
    }
    if let Some(home) = platform::home() {
        for root in [
            home.join(".config/heroic"),
            home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        ] {
            for file in std::fs::read_dir(root.join("GamesConfig"))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .take(512)
            {
                let Ok(value) = discovery::json(&file.path()) else {
                    continue;
                };
                for row in value.as_object().into_iter().flat_map(|m| m.values()) {
                    if row
                        .get("winePrefix")
                        .and_then(|v| v.as_str())
                        .is_some_and(|p| {
                            crate::epic::key(Path::new(p)) == crate::epic::key(&prefix.path)
                        })
                        && let Some(bin) = row.pointer("/wineVersion/bin").and_then(|v| v.as_str())
                    {
                        if row.pointer("/wineVersion/type").and_then(|v| v.as_str())
                            == Some("proton")
                        {
                            proton = Some(PathBuf::from(bin));
                        } else if Path::new(bin).is_file() {
                            program = Some(bin.into());
                        }
                    }
                }
            }
        }
    }
    let mut extra_env = std::collections::BTreeMap::new();
    if prefix.client == "Lutris" {
        let (configured, env) = lutris_runner(&prefix.path)?;
        program = Some(configured);
        extra_env = env;
    }
    let mut values = vec![exe.to_string_lossy().into_owned()];
    values.extend(args);
    let mut action = if let Some(proton) = proton {
        if let Some(umu) = discovery::program("umu-run") {
            let mut action = catalog::command("Proton", umu, values);
            if let ActionTarget::Command { env, .. } = &mut action.target {
                env.insert(
                    "PROTONPATH".into(),
                    proton.parent()?.to_string_lossy().into(),
                );
                env.insert("GAMEID".into(), "umu-default".into());
            }
            action
        } else if prefix.client == "Proton" {
            values.insert(0, "run".into());
            let sniper = steam_apps
                .as_deref()
                .map(|apps| apps.join("common/SteamLinuxRuntime_sniper/run"))
                .filter(|p| p.is_file());
            let mut action = if let Some(sniper) = sniper {
                let mut wrapped = vec!["--".into(), proton.to_string_lossy().into()];
                wrapped.extend(values);
                catalog::command("Proton", sniper.to_string_lossy().into(), wrapped)
            } else {
                catalog::command("Proton", proton.to_string_lossy().into(), values)
            };
            if let ActionTarget::Command { env, .. } = &mut action.target {
                env.insert(
                    "STEAM_COMPAT_DATA_PATH".into(),
                    prefix.path.parent()?.to_string_lossy().into(),
                );
                if let Some(root) = steam_root {
                    env.insert(
                        "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
                        root.to_string_lossy().into(),
                    );
                }
            }
            action
        } else {
            return None;
        }
    } else {
        catalog::command(&prefix.client, program?, values)
    };
    if let ActionTarget::Command { env, .. } = &mut action.target {
        env.extend(extra_env);
        env.insert("WINEPREFIX".into(), prefix.path.to_string_lossy().into());
    }
    Some(action)
}

pub(crate) fn steam_shortcut_action(prefix: &Location) -> Option<GameAction> {
    if !prefix.local || prefix.os != Os::host() || prefix.client != "Proton" {
        return None;
    }
    let appid = prefix
        .path
        .parent()?
        .file_name()?
        .to_str()?
        .parse::<u32>()
        .ok()?;
    let apps = prefix
        .path
        .ancestors()
        .find(|p| p.file_name().is_some_and(|s| s == "steamapps"))?;
    let steam_root = steam_client_root(apps)?;
    if !steam_shortcut_exists(&steam_root, appid) {
        return None;
    }
    let game_id = ((appid as u64) << 32) | 0x0200_0000;
    crate::client_control::shortcut_launch_action(&steam_root, game_id)
}

pub(crate) fn steam_proton_game(prefix: &Location, exe: &Path) -> Option<GameAction> {
    if !prefix.local
        || prefix.os != Os::host()
        || prefix.client != "Proton"
        || !prefix.path.is_dir()
        || !exe.is_file()
    {
        return None;
    }
    let compat = prefix.path.parent()?;
    let appid = compat.file_name()?.to_str()?.parse::<u32>().ok()?;
    let apps = prefix.path.ancestors().find(|p| p.ends_with("steamapps"))?;
    let root = steam_client_root(apps)?;
    let proton = remembered_proton(&prefix.path)?;
    let manifest = steam::read_text(&proton.parent()?.join("toolmanifest.vdf")).ok()?;
    let runtime_id = crate::vdf::parse(&manifest)
        .ok()?
        .get("manifest")?
        .field("require_tool_appid")?
        .parse::<u32>()
        .ok()?;
    let runtime = crate::steam_control::installed_app_dir(&root, runtime_id)?.join("run");
    if !runtime.is_file() {
        return None;
    }
    let cwd = exe.parent()?.to_str()?.to_owned();
    let env = [
        ("STEAM_COMPAT_DATA_PATH", compat.to_str()?.to_owned()),
        (
            "STEAM_COMPAT_CLIENT_INSTALL_PATH",
            root.to_str()?.to_owned(),
        ),
        ("SteamAppId", appid.to_string()),
    ];
    // The existing prefix was initialized by Steam. Keep its configuration and drive mappings.
    let args = ["--", proton.to_str()?, "runinprefix", exe.to_str()?].map(str::to_owned);
    if root
        .components()
        .any(|part| part.as_os_str() == "com.valvesoftware.Steam")
    {
        // Environment passed as options reaches Steam even when Raesir's Flatpak
        // invokes the host's flatpak command through its forwarding helper.
        let mut command = vec![
            "run".into(),
            format!("--command={}", runtime.to_str()?),
            format!("--cwd={cwd}"),
        ];
        command.extend(env.map(|(key, value)| format!("--env={key}={value}")));
        command.push("com.valvesoftware.Steam".into());
        command.extend(args);
        return Some(catalog::command(
            "Proton",
            discovery::program("flatpak")?,
            command,
        ));
    }
    let mut action = catalog::command("Proton", runtime.to_str()?.to_owned(), args.into());
    if let ActionTarget::Command {
        env: vars,
        cwd: working,
        ..
    } = &mut action.target
    {
        vars.extend(env.map(|(key, value)| (key.to_owned(), value)));
        *working = Some(cwd);
    }
    Some(action)
}

fn steam_shortcut_exists(steam_root: &Path, appid: u32) -> bool {
    let target = appid.to_le_bytes();
    std::fs::read_dir(steam_root.join("userdata"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .take(64)
        .any(|entry| {
            std::fs::read(entry.path().join("config/shortcuts.vdf"))
                .ok()
                .is_some_and(|bytes| shortcuts_vdf_has_appid(&bytes, target))
        })
}

fn shortcuts_vdf_has_appid(bytes: &[u8], target: [u8; 4]) -> bool {
    bytes.windows(11).any(|w| {
        w[0] == 0x02
            && w[1..6].eq_ignore_ascii_case(b"appid")
            && w[6] == 0x00
            && w[7..11] == target
    })
}

pub(crate) fn steam_client_root(apps: &Path) -> Option<PathBuf> {
    let canonical_apps = apps.canonicalize().ok()?;
    apps.parent()
        .filter(|p| p.join("linux64/steamclient.so").is_file())
        .map(Path::to_path_buf)
        .or_else(|| {
            platform::local_sources()
                .into_iter()
                .map(|s| PathBuf::from(s.path))
                .find(|p| {
                    crate::steam_control::libraries(p)
                        .iter()
                        .any(|(_, library)| {
                            library.join("steamapps").canonicalize().ok().as_ref()
                                == Some(&canonical_apps)
                        })
                })
        })
        .or_else(|| apps.parent().map(Path::to_path_buf))
}

pub fn matches(prefix: &Location, game: &LibraryGame, report: &Report) -> bool {
    if prefix.local && !catalog::local(&game.installations) {
        let sources = match game.store.as_str() {
            "ea" => report
                .ea
                .games
                .iter()
                .find(|g| g.id == game.id)
                .map(|g| &g.library_sources),
            "epic" => report
                .epic
                .games
                .iter()
                .find(|g| g.app_name == game.id)
                .map(|g| &g.library_sources),
            _ => None,
        };
        if Path::new(&game.source).starts_with(&prefix.path)
            || sources.is_some_and(|sources| {
                sources
                    .iter()
                    .any(|source| Path::new(source).starts_with(&prefix.path))
            })
        {
            return true;
        }
    }
    if game.installations.iter().any(|i| {
        i.os == Os::host()
            && (Path::new(&i.path).starts_with(&prefix.path)
                || Path::new(&i.library).starts_with(&prefix.path))
    }) {
        return true;
    }
    let ini = prefix
        .path
        .join("drive_c/ProgramData/EA Desktop/machine.ini");
    if let Ok(text) = steam::read_text(&ini) {
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=')
                && key.trim().eq_ignore_ascii_case("downloadinplacedir")
                && let Some(path) =
                    discovery::resolve(value.trim().trim_matches('"'), prefix, report)
                && game
                    .installations
                    .iter()
                    .any(|i| i.os == Os::host() && Path::new(&i.path).starts_with(&path))
            {
                return true;
            }
        }
    }
    false
}

fn remembered_proton(prefix: &Path) -> Option<PathBuf> {
    let text = steam::read_text(&prefix.parent()?.join("config_info")).ok()?;
    for line in text.lines().filter(|s| s.starts_with('/')) {
        for parent in Path::new(line).ancestors().take(6) {
            let script = parent.join("proton");
            if script.is_file() {
                return Some(script);
            }
        }
    }
    None
}

fn lutris_runner(prefix: &Path) -> Option<(String, std::collections::BTreeMap<String, String>)> {
    let home = platform::home()?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    for file in std::fs::read_dir(config.join("lutris/games"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .take(2048)
    {
        let Ok(text) = steam::read_text(&file.path()) else {
            continue;
        };
        let Ok(value) = serde_yaml_ng::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(raw) = value.pointer("/game/prefix").and_then(|v| v.as_str()) else {
            continue;
        };
        let path = raw
            .strip_prefix("~/")
            .map(|p| home.join(p))
            .unwrap_or_else(|| PathBuf::from(raw));
        if crate::epic::key(&path) != crate::epic::key(prefix) {
            continue;
        }
        let version = value.pointer("/wine/version").and_then(|v| v.as_str())?;
        let program = match version {
            "system" => discovery::program("wine")?,
            "custom" => value
                .pointer("/wine/custom_wine_path")
                .and_then(|v| v.as_str())?
                .into(),
            name if !name.contains(['/', '\\']) && !name.contains("..") => data
                .join("lutris/runners/wine")
                .join(name)
                .join("bin/wine")
                .to_string_lossy()
                .into(),
            _ => return None,
        };
        if !Path::new(&program).is_file() {
            return None;
        }
        let env = value
            .pointer("/system/env")
            .and_then(|v| v.as_object())
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.into())))
            .collect();
        return Some((program, env));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstalled_games_match_their_local_client_profile_without_changing_installed_routing() {
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        let mut prefix = Location {
            path: "/fixture/prefix".into(),
            os: Os::host(),
            local: true,
            client: "Proton".into(),
            drive_c: None,
        };
        let mut game = catalog::entry(
            "ubisoft",
            "42",
            "Game",
            vec![],
            "/fixture/prefix/drive_c/users/user/cache/configurations",
        );
        assert!(matches(&prefix, &game, &report));
        prefix.local = false;
        assert!(!matches(&prefix, &game, &report));
        prefix.local = true;
        game.store = "epic".into();
        game.source = "epic".into();
        report.epic.games.push(EpicGame {
            app_name: game.id.clone(),
            title: game.title.clone(),
            native_app: None,
            installations: vec![],
            library_sources: vec!["/fixture/prefix/drive_c/profile".into()],
        });
        assert!(matches(&prefix, &game, &report));
        game.installations.push(Installation {
            library: "/another/prefix/profile".into(),
            path: "/another/prefix/game".into(),
            os: Os::host(),
            state: "installed".into(),
            last_seen: 0,
        });
        assert!(!matches(&prefix, &game, &report));
    }

    #[test]
    fn proton_reuses_the_runner_recorded_by_the_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let runner = dir.path().join("selected-proton");
        std::fs::create_dir_all(runner.join("files/share/fonts")).unwrap();
        std::fs::write(runner.join("proton"), "fixture, never executed").unwrap();
        let compat = dir.path().join("compatdata/42");
        std::fs::create_dir_all(compat.join("pfx")).unwrap();
        std::fs::write(
            compat.join("config_info"),
            format!("version\n{}\n", runner.join("files/share/fonts").display()),
        )
        .unwrap();
        assert_eq!(
            remembered_proton(&compat.join("pfx")),
            Some(runner.join("proton"))
        );
        std::fs::remove_file(runner.join("proton")).unwrap();
        assert_eq!(remembered_proton(&compat.join("pfx")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn steam_shortcut_action_uses_rungameid_and_proton_fallback_uses_sniper() {
        let dir = tempfile::tempdir().unwrap();
        let steam = dir.path().join("Steam");
        let apps = steam.join("steamapps");
        let appid: u32 = 3016445442;
        let compat = apps.join(format!("compatdata/{appid}"));
        let pfx = compat.join("pfx");
        let exe = pfx.join("drive_c/Games/WoT/wgc_api.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        std::fs::create_dir_all(steam.join("linux64")).unwrap();
        std::fs::write(steam.join("linux64/steamclient.so"), b"").unwrap();
        std::fs::write(steam.join("steam.sh"), b"").unwrap();

        let proton = apps.join("common/Proton - Experimental/proton");
        let sniper = apps.join("common/SteamLinuxRuntime_sniper/run");
        std::fs::create_dir_all(proton.parent().unwrap()).unwrap();
        std::fs::create_dir_all(sniper.parent().unwrap()).unwrap();
        std::fs::write(&proton, b"").unwrap();
        std::fs::write(&sniper, b"").unwrap();

        let location = Location {
            path: pfx.clone(),
            drive_c: Some(pfx.join("drive_c")),
            os: Os::Linux,
            local: true,
            client: "Proton".into(),
        };

        // Without shortcuts.vdf, no shortcut action; wine() wraps proton via SteamLinuxRuntime_sniper.
        assert!(steam_shortcut_action(&location).is_none());
        let fallback = wine(&location, &exe, vec!["--open".into()]).unwrap();
        let ActionTarget::Command { program, args, .. } = fallback.target else {
            panic!("expected command");
        };
        if discovery::program("umu-run").is_none() {
            assert_eq!(program, sniper.to_string_lossy());
            assert_eq!(args[0], "--");
            assert_eq!(args[1], proton.to_string_lossy());
            assert_eq!(args[2], "run");
        }

        // With shortcuts.vdf entry, steam_shortcut_action emits steam://rungameid/<64-bit id>.
        let shortcuts = steam.join("userdata/123/config/shortcuts.vdf");
        std::fs::create_dir_all(shortcuts.parent().unwrap()).unwrap();
        let mut vdf = b"\x00shortcuts\x00\x000\x00\x02appid\x00".to_vec();
        vdf.extend_from_slice(&appid.to_le_bytes());
        vdf.extend_from_slice(b"\x08\x08");
        std::fs::write(&shortcuts, vdf).unwrap();
        let shortcut = steam_shortcut_action(&location).unwrap();
        let ActionTarget::Command { args, .. } = shortcut.target else {
            panic!("expected command");
        };
        assert_eq!(
            args.last().map(String::as_str),
            Some("steam://rungameid/12955534523591819264")
        );
    }
}
