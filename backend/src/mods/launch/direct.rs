//! Modded launches for games whose mods Raesir installs straight into the game
//! folder: start a script extender in place of the game, set the Wine DLL
//! overrides that proxy-DLL loaders need, and pass mod switches such as
//! Cyberpunk 2077's `-modded`, which makes the game deploy REDmods at startup.
use super::*;
use crate::mods::{activation, modde::Target};

pub(in crate::mods) struct DirectPlan {
    /// Script extender to start instead of the game.
    pub(super) loader: Option<PathBuf>,
    /// Lowercase executable names Steam may start, which the loader replaces.
    pub(super) swap: Vec<String>,
    /// The game's own executable, for launches outside Steam without a loader.
    pub(super) exe: Option<PathBuf>,
    pub(super) dll: Vec<String>,
    pub(super) args: Vec<String>,
}

impl DirectPlan {
    pub(super) fn dll_overrides(&self) -> Option<String> {
        (!self.dll.is_empty()).then(|| format!("{}=n,b", self.dll.join(",")))
    }
}

struct Launcher {
    game_id: &'static str,
    /// Game executable first, then any launcher Steam starts instead.
    exes: &'static [&'static str],
    loader: Option<&'static str>,
}

const LAUNCHERS: &[Launcher] = &[
    Launcher {
        game_id: "skyrim-se",
        exes: &["SkyrimSE.exe", "SkyrimSELauncher.exe"],
        loader: Some("skse64_loader.exe"),
    },
    Launcher {
        game_id: "skyrim-ae",
        exes: &["SkyrimSE.exe", "SkyrimSELauncher.exe"],
        loader: Some("skse64_loader.exe"),
    },
    Launcher {
        game_id: "fallout4",
        exes: &["Fallout4.exe", "Fallout4Launcher.exe"],
        loader: Some("f4se_loader.exe"),
    },
    Launcher {
        game_id: "starfield",
        exes: &["Starfield.exe"],
        loader: Some("sfse_loader.exe"),
    },
    Launcher {
        game_id: "fallout-new-vegas",
        exes: &["FalloutNV.exe", "FalloutNVLauncher.exe"],
        loader: Some("nvse_loader.exe"),
    },
    Launcher {
        game_id: "oblivion",
        exes: &["Oblivion.exe", "OblivionLauncher.exe"],
        loader: Some("obse_loader.exe"),
    },
    Launcher {
        game_id: "oblivion-remastered",
        exes: &["OblivionRemastered.exe"],
        loader: Some("OblivionRemastered/Binaries/Win64/obse64_loader.exe"),
    },
    Launcher {
        game_id: "cyberpunk2077",
        exes: &["bin/x64/Cyberpunk2077.exe"],
        loader: None,
    },
    Launcher {
        game_id: "fallout76",
        exes: &["Fallout76.exe"],
        loader: None,
    },
    Launcher {
        game_id: "bannerlord",
        exes: &[
            "bin/Win64_Shipping_Client/Bannerlord.exe",
            "bin/Win64_Shipping_Client/TaleWorlds.MountAndBlade.Launcher.exe",
            "bin/Win64_Shipping_Client/TaleWorlds.MountAndBlade.Launcher.Singleplayer.exe",
        ],
        // BLSE takes the same arguments and loads Harmony-based mods.
        loader: Some("bin/Win64_Shipping_Client/Bannerlord.BLSE.Standalone.exe"),
    },
];

const BANNERLORD_OFFICIAL: &[&str] = &[
    "Native",
    "SandBoxCore",
    "CustomBattle",
    "SandBox",
    "StoryMode",
    "BirthAndDeath",
];

struct BannerlordModule {
    id: String,
    official: bool,
    depends: Vec<String>,
}

fn bannerlord_module(path: &Path) -> Option<BannerlordModule> {
    let xml = fs::read_to_string(activation::join_ci(path, "SubModule.xml")).ok()?;
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).ok()?;
    let value = |tag: &str| {
        doc.root_element()
            .children()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.attribute("value"))
    };
    let id = value("Id")?.trim().to_owned();
    let category = value("ModuleCategory").unwrap_or("Singleplayer");
    if id.is_empty()
        || category.to_ascii_lowercase().contains("multiplayer")
        || category.eq_ignore_ascii_case("server")
    {
        return None;
    }
    let official = value("Official").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        || value("ModuleType").is_some_and(|v| v.eq_ignore_ascii_case("official"));
    let depends = doc
        .descendants()
        .filter(|n| n.has_tag_name("DependedModule"))
        .filter(|n| {
            !n.attribute("Optional")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        })
        .filter_map(|n| n.attribute("Id"))
        .map(str::to_owned)
        .collect();
    Some(BannerlordModule {
        id,
        official,
        depends,
    })
}

/// Bannerlord's `_MODULES_*Native*…*_MODULES_` argument: official modules,
/// then every other singleplayer module, each after the modules it depends on.
/// `None` when only official modules are installed.
fn bannerlord_modules(install: &Path) -> Option<String> {
    let mut modules: Vec<BannerlordModule> = fs::read_dir(activation::join_ci(install, "Modules"))
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| bannerlord_module(&e.path()))
        .collect();
    if modules.iter().all(|m| m.official) {
        return None;
    }
    let rank = |m: &BannerlordModule| {
        BANNERLORD_OFFICIAL
            .iter()
            .position(|id| id.eq_ignore_ascii_case(&m.id))
            .unwrap_or(if m.official {
                BANNERLORD_OFFICIAL.len()
            } else {
                usize::MAX
            })
    };
    modules.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase()))
    });
    let present: Vec<String> = modules.iter().map(|m| m.id.to_lowercase()).collect();
    let mut order: Vec<String> = Vec::new();
    let mut placed = std::collections::HashSet::new();
    // Repeatedly place the first module whose present dependencies are placed;
    // a dependency cycle falls back to the sorted order.
    while order.len() < modules.len() {
        let next = modules
            .iter()
            .find(|m| {
                !placed.contains(&m.id.to_lowercase())
                    && m.depends.iter().all(|d| {
                        let d = d.to_lowercase();
                        placed.contains(&d) || !present.contains(&d)
                    })
            })
            .or_else(|| {
                modules
                    .iter()
                    .find(|m| !placed.contains(&m.id.to_lowercase()))
            })?;
        placed.insert(next.id.to_lowercase());
        order.push(next.id.clone());
    }
    Some(format!("_MODULES_*{}*_MODULES_", order.join("*")))
}

fn existing(install: &Path, relative: &str) -> Option<PathBuf> {
    Some(activation::join_ci(install, relative)).filter(|p| p.is_file())
}

/// REDmods are folders in `mods/` with an `info.json`. The game deploys them at
/// startup when it receives `-modded` and the free REDmod DLC is installed.
fn redmods_ready(install: &Path) -> bool {
    existing(install, "tools/redmod/bin/redMod.exe").is_some()
        && fs::read_dir(activation::join_ci(install, "mods"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| activation::join_ci(&entry.path(), "info.json").is_file())
}

pub(in crate::mods) fn plan(target: &Target) -> Option<DirectPlan> {
    let launcher = LAUNCHERS.iter().find(|l| l.game_id == target.rule.game_id);
    let loader = launcher
        .and_then(|l| l.loader)
        .and_then(|relative| existing(&target.install, relative));
    let exes = launcher.map_or(&[][..], |l| l.exes);
    let exe = exes
        .iter()
        .find_map(|relative| existing(&target.install, relative));
    let swap = exes
        .iter()
        .filter_map(|relative| Path::new(relative).file_name()?.to_str())
        .map(str::to_lowercase)
        .collect();
    let mut dll: Vec<String> = target
        .rule
        .plugin
        .wine_dll_overrides(&target.install)
        .into_iter()
        .collect();
    dll.dedup();
    let mut args = Vec::new();
    if target.rule.game_id == "cyberpunk2077" && redmods_ready(&target.install) {
        args.push("-modded".to_owned());
    }
    let mut loader = loader;
    if target.rule.game_id == "bannerlord" {
        let Some(modules) = bannerlord_modules(&target.install) else {
            return None;
        };
        // Without BLSE, start the game itself instead of the official launcher.
        loader = loader.or_else(|| exe.clone());
        args.extend(["/singleplayer".to_owned(), modules]);
    }
    (loader.is_some() || !dll.is_empty() || !args.is_empty()).then_some(DirectPlan {
        loader,
        swap,
        exe,
        dll,
        args,
    })
}

/// Whether a modded launch would differ from Play for this game.
pub fn available(game: &LibraryGame) -> bool {
    matches!(game.store.as_str(), "steam" | "epic" | "epic_v2" | "gog")
        && Target::resolve(game).is_some_and(|target| plan(&target).is_some())
}

impl Manager {
    pub(in crate::mods) fn launch_direct(
        &self,
        report: &Report,
        game: &LibraryGame,
        target: Target,
        extra_args: &[String],
    ) -> Result<LaunchTask, String> {
        if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some()
            && !super::super::diagnostic_launch_enabled()
        {
            return Err("Game launches are disabled in this diagnostic profile".into());
        }
        let _ = report;
        let plan = plan(&target).ok_or("This game has no mod loader to start. Use Play.")?;
        let _guard = self.operation.lock().unwrap_or_else(|e| e.into_inner());
        let lease = self.game_lease(&target.install)?;
        if game_running(&target.install)
            || self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&target.install)
        {
            return Err("Close the game before starting it with mods".into());
        }
        activation::refresh(&target, self);
        if game.store == "steam" && cfg!(target_os = "linux") {
            return self.launch_steam_direct(
                game,
                target.install.clone(),
                &plan,
                extra_args,
                lease,
            );
        }
        let program = plan
            .loader
            .clone()
            .or_else(|| plan.exe.clone())
            .ok_or("Could not find the game's executable")?;
        let mut args = plan.args.clone();
        args.extend(extra_args.iter().cloned());
        let mut command = if cfg!(target_os = "linux") {
            let prefix = target.prefix.clone().ok_or(
                "Could not find this game's Wine prefix. Start it once from its launcher.",
            )?;
            let location = crate::discovery::Location {
                path: prefix,
                os: Os::Linux,
                local: true,
                client: "Heroic".into(),
                drive_c: None,
            };
            let action = wine_runtime::wine(&location, &program, args)
                .ok_or("Could not find this game's Wine or Proton runner")?;
            let ActionTarget::Command {
                program, args, env, ..
            } = action.target
            else {
                return Err("Invalid Wine launch command".into());
            };
            let mut command = Command::new(program);
            command.args(args).envs(env);
            command
        } else {
            let mut command = Command::new(&program);
            command.args(args);
            command
        };
        if let Some(overrides) = plan.dll_overrides() {
            command.env("WINEDLLOVERRIDES", overrides);
        }
        let mut child = command
            .current_dir(program.parent().unwrap_or(&target.install))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start the modded game: {e}"))?;
        let install = target.install.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _lease = lease;
            let exited = child.wait();
            // Script extenders start the game and exit; follow the game itself.
            while game_running(&install) {
                std::thread::sleep(Duration::from_secs(1));
            }
            let _ = tx.send(
                exited
                    .map(|_| ())
                    .map_err(|e| format!("Could not wait for the modded game: {e}")),
            );
        });
        Ok(LaunchTask(rx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Installation;

    fn game(id: &str, root: &Path) -> LibraryGame {
        crate::catalog::entry(
            "steam",
            id,
            "Fixture",
            vec![Installation {
                library: root.to_string_lossy().into_owned(),
                path: root.to_string_lossy().into_owned(),
                os: Os::host(),
                state: "installed".into(),
                last_seen: 0,
            }],
            "fixture",
        )
    }

    #[test]
    fn script_extenders_are_found_case_insensitively_and_swap_steam_executables() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Skyrim Special Edition");
        fs::create_dir_all(root.join("Data")).unwrap();
        fs::write(root.join("SkyrimSE.exe"), b"MZ").unwrap();
        let skyrim = game("489830", &root);
        assert!(!available(&skyrim));
        fs::write(root.join("SKSE64_Loader.exe"), b"MZ").unwrap();
        assert!(available(&skyrim));
        let plan = plan(&Target::resolve(&skyrim).unwrap()).unwrap();
        assert_eq!(
            plan.loader.unwrap().file_name().unwrap(),
            "SKSE64_Loader.exe"
        );
        assert_eq!(plan.swap, ["skyrimse.exe", "skyrimselauncher.exe"]);
        assert!(plan.args.is_empty());
    }

    #[test]
    fn cyberpunk_passes_modded_for_redmods_and_overrides_proxy_dlls() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Cyberpunk 2077");
        fs::create_dir_all(root.join("bin/x64")).unwrap();
        fs::create_dir_all(root.join("archive/pc/mod")).unwrap();
        let cyberpunk = game("1091500", &root);
        assert!(!available(&cyberpunk));
        fs::create_dir_all(root.join("mods/Fixture")).unwrap();
        fs::write(root.join("mods/Fixture/info.json"), "{}").unwrap();
        // REDmods need the REDmod DLC's tool before -modded has any effect.
        assert!(!available(&cyberpunk));
        fs::create_dir_all(root.join("tools/redmod/bin")).unwrap();
        fs::write(root.join("tools/redmod/bin/redMod.exe"), b"MZ").unwrap();
        let plan = plan(&Target::resolve(&cyberpunk).unwrap()).unwrap();
        assert_eq!(plan.args, ["-modded"]);
        assert!(plan.loader.is_none());
        fs::write(root.join("bin/x64/version.dll"), b"MZ").unwrap();
        let plan = super::plan(&Target::resolve(&cyberpunk).unwrap()).unwrap();
        assert!(plan.dll_overrides().unwrap().contains("version"));
    }

    #[test]
    fn bannerlord_starts_with_installed_modules_after_their_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Mount & Blade II Bannerlord");
        let bin = root.join("bin/Win64_Shipping_Client");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("Bannerlord.exe"), b"MZ").unwrap();
        let module = |id: &str, extra: &str| {
            let path = root.join("Modules").join(id);
            fs::create_dir_all(&path).unwrap();
            fs::write(
                path.join("SubModule.xml"),
                format!("<Module><Id value=\"{id}\"/>{extra}</Module>"),
            )
            .unwrap();
        };
        for id in [
            "Native",
            "SandBoxCore",
            "SandBox",
            "StoryMode",
            "CustomBattle",
        ] {
            module(id, "<Official value=\"true\"/>");
        }
        module(
            "Multiplayer",
            "<Official value=\"true\"/><ModuleCategory value=\"Multiplayer\"/>",
        );
        let bannerlord = game("261550", &root);
        assert!(!available(&bannerlord));
        module(
            "AMod",
            "<DependedModules><DependedModule Id=\"ZHarmony\"/><DependedModule Id=\"Native\"/></DependedModules>",
        );
        module("ZHarmony", "");
        assert!(available(&bannerlord));
        let plan = plan(&Target::resolve(&bannerlord).unwrap()).unwrap();
        assert_eq!(plan.loader.unwrap().file_name().unwrap(), "Bannerlord.exe");
        assert!(
            plan.swap
                .contains(&"taleworlds.mountandblade.launcher.exe".to_owned())
        );
        assert_eq!(
            plan.args,
            [
                "/singleplayer",
                "_MODULES_*Native*SandBoxCore*CustomBattle*SandBox*StoryMode*ZHarmony*AMod*_MODULES_"
            ]
        );
        fs::write(bin.join("Bannerlord.BLSE.Standalone.exe"), b"MZ").unwrap();
        let plan = super::plan(&Target::resolve(&bannerlord).unwrap()).unwrap();
        assert_eq!(
            plan.loader.unwrap().file_name().unwrap(),
            "Bannerlord.BLSE.Standalone.exe"
        );
    }
}
