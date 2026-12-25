use crate::model::*;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

pub fn perform(report: &Report, key: &str, kind: &str) -> Result<String, String> {
    let action = resolve(report, key, kind)?;
    if kind == "launch"
        && let ActionTarget::Url { url } = &action.target
    {
        if action.client == "Steam" {
            return launch_with_args(report, key, &[]);
        }
        if action.client == "Heroic" {
            let game = report
                .catalog
                .iter()
                .find(|game| game.key == key)
                .ok_or("Game is no longer in the library")?;
            return launch_heroic(game, url);
        }
        #[cfg(windows)]
        if let Some(target) = windows_silent_url_launch(&action.client, url) {
            dispatch_background(&target)?;
            return Ok(action.note.unwrap_or_else(|| {
                format!("Sent to {}", crate::catalog::client_label(&action.client))
            }));
        }
    }
    if kind == "launch" && matches!(action.target, ActionTarget::Command { .. }) {
        crate::emulation::sync_controller_for_launch(&action.client);
        #[cfg(target_os = "linux")]
        match crate::runtime::prepare_proton_launch(&action.target)? {
            crate::runtime::PreparedLaunch::Direct(target) => launch_watched(&target)?,
            crate::runtime::PreparedLaunch::ReusedContainer {
                target,
                fallback,
                compat,
            } => {
                if let Err(err) = launch_watched(&target) {
                    if crate::runtime::reused_container_gone(&compat) {
                        launch_watched(&fallback)?;
                    } else {
                        return Err(err);
                    }
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        launch_watched(&action.target)?;
    } else {
        dispatch(&action.target)?;
    }
    Ok(action
        .note
        .unwrap_or_else(|| format!("Sent to {}", crate::catalog::client_label(&action.client))))
}

/// Start an installed Steam game, with optional per-launch game arguments.
pub fn launch_with_args(report: &Report, key: &str, args: &[String]) -> Result<String, String> {
    let action = resolve(report, key, "launch")?;
    let game = report
        .catalog
        .iter()
        .find(|g| g.key == key)
        .ok_or("Game is no longer in the library")?;
    if game.store != "steam" || !matches!(action.target, ActionTarget::Url { .. }) {
        return Err("This client does not support launch arguments".into());
    }
    let appid = game.id.parse::<u32>().map_err(|_| "Invalid Steam app ID")?;
    let installation = game
        .installations
        .iter()
        .find(|i| i.os == Os::host() && matches!(i.state.as_str(), "installed" | "external"))
        .ok_or("This game is not installed on this OS")?;
    let root = crate::runtime::steam_client_root(std::path::Path::new(&installation.library))
        .ok_or("Could not find the owning Steam client")?;
    crate::client_control::launch_app(
        &root,
        appid,
        std::path::Path::new(&installation.path),
        args,
    )?;
    Ok("Sent to Steam".into())
}

fn launch_heroic(game: &LibraryGame, url: &str) -> Result<String, String> {
    let flatpak = game.installations.iter().any(|installation| {
        installation.os == Os::host()
            && installation.library.contains("com.heroicgameslauncher.hgl")
    });
    let runner = if flatpak && cfg!(target_os = "linux") {
        crate::discovery::program("flatpak").map(|program| {
            (
                program,
                vec!["run".into(), "com.heroicgameslauncher.hgl".into()],
            )
        })
    } else {
        let program = crate::discovery::program("heroic");
        #[cfg(windows)]
        let program = program.or_else(|| {
            [
                ("LOCALAPPDATA", "Programs/heroic"),
                ("ProgramFiles", "Heroic"),
            ]
            .into_iter()
            .filter_map(|(variable, relative)| {
                std::env::var_os(variable).map(|p| {
                    std::path::PathBuf::from(p)
                        .join(relative)
                        .join("Heroic.exe")
                })
            })
            .find(|path| path.is_file())
            .map(|path| path.to_string_lossy().into_owned())
        });
        program
            .map(|program| (program, Vec::new()))
            .or_else(|| crate::discovery::desktop_command("heroic"))
    };
    let (program, mut args) = runner.ok_or("Could not find Heroic's background launcher")?;
    args.extend(["--no-gui".into(), url.into()]);
    dispatch_background(&crate::catalog::command("Heroic", program, args).target)?;
    Ok("Sent to Heroic".into())
}

#[cfg(any(windows, test))]
fn silent_client_launch_target(
    client: &str,
    url: &str,
    candidates: &[std::path::PathBuf],
) -> Option<ActionTarget> {
    let (flag, executables): (&str, &[&str]) = match client {
        "Ubisoft Connect" => ("-uplay_silent", &["upc.exe", "UbisoftConnect.exe"]),
        "EA app" => ("--silent", &["EADesktop.exe", "EALauncher.exe"]),
        _ => return None,
    };
    let program = candidates.iter().find_map(|candidate| {
        if candidate.is_file() {
            return Some(candidate.clone());
        }
        executables
            .iter()
            .map(|name| candidate.join(name))
            .find(|path| path.is_file())
    })?;
    Some(
        crate::catalog::command(
            client,
            program.to_string_lossy().into_owned(),
            vec![flag.into(), url.into()],
        )
        .target,
    )
}

#[cfg(windows)]
fn windows_reg_value(key: &str, value: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::process::CommandExt;
    let output = Command::new("reg")
        .creation_flags(0x08000000)
        .args(["query", key, "/v", value])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            line.split_once("REG_SZ")
                .or_else(|| line.split_once("REG_EXPAND_SZ"))
                .map(|(_, path)| path.trim().trim_matches('"'))
                .filter(|path| !path.is_empty())
                .map(std::path::PathBuf::from)
        })
}

#[cfg(windows)]
fn windows_silent_url_launch(client: &str, url: &str) -> Option<ActionTarget> {
    let mut candidates = Vec::new();
    match client {
        "Ubisoft Connect" => {
            for key in [
                r"HKLM\SOFTWARE\WOW6432Node\Ubisoft\Launcher",
                r"HKLM\SOFTWARE\Ubisoft\Launcher",
            ] {
                if let Some(dir) = windows_reg_value(key, "InstallDir") {
                    candidates.push(dir);
                }
            }
            for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
                if let Some(base) = std::env::var_os(variable) {
                    candidates.push(
                        std::path::PathBuf::from(base)
                            .join("Ubisoft")
                            .join("Ubisoft Game Launcher"),
                    );
                }
            }
        }
        "EA app" => {
            for key in [
                r"HKLM\SOFTWARE\Electronic Arts\EA Desktop",
                r"HKLM\SOFTWARE\WOW6432Node\Electronic Arts\EA Desktop",
            ] {
                for value in ["ClientPath", "InstallLocation", "LauncherAppPath"] {
                    if let Some(path) = windows_reg_value(key, value) {
                        candidates.push(path);
                    }
                }
            }
            for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(base) = std::env::var_os(variable) {
                    candidates.push(
                        std::path::PathBuf::from(base)
                            .join("Electronic Arts")
                            .join("EA Desktop")
                            .join("EA Desktop"),
                    );
                }
            }
        }
        _ => return None,
    }
    silent_client_launch_target(client, url, &candidates)
}

pub fn resolve(report: &Report, key: &str, kind: &str) -> Result<GameAction, String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Client actions are disabled in this diagnostic profile".into());
    }
    let game = report
        .catalog
        .iter()
        .find(|g| g.key == key)
        .ok_or("Game is no longer in the library")?;
    if kind == "install" {
        check_install(game)?;
    }
    let library = (kind == "library")
        .then(|| library_action(game))
        .transpose()?;
    let action = match kind {
        "launch" => &game.launch,
        "install" => &game.install,
        "store" => &game.store_page,
        "uninstall" => &game.uninstall,
        "library" => &library,
        _ => return Err("Unknown game action".into()),
    }
    .as_ref()
    .ok_or("This client does not expose that action here")?;
    if kind == "install" && !can_install(game) {
        return Err("Background installation is unavailable for this game".into());
    }
    if kind == "uninstall" && !background_uninstall(game) {
        return Err("Background removal is unavailable for this game".into());
    }
    if let ActionTarget::Steam {
        appid, operation, ..
    } = &action.target
        && (game.store != "steam"
            || game.id.parse::<u32>().ok() != Some(*appid)
            || operation.as_str() != kind)
    {
        return Err("This Steam action no longer matches the selected game".into());
    }
    if ["launch", "uninstall"].contains(&kind) && !crate::catalog::local(&game.installations) {
        return Err("This game is not installed on this OS".into());
    }
    Ok(action.clone())
}

pub fn install_limitation(game: &LibraryGame) -> Option<&'static str> {
    if game.xbox_console_only {
        Some(crate::ferestre::CONSOLE_ONLY_MESSAGE)
    } else if game.ferestre_unsupported_package {
        Some(crate::ferestre::UNSUPPORTED_PACKAGE_MESSAGE)
    } else {
        None
    }
}

fn check_install(game: &LibraryGame) -> Result<(), String> {
    if let Some(reason) = install_limitation(game) {
        return Err(reason.into());
    }
    if !game.in_library || !game.client_os.contains(&Os::host()) {
        return Err("This game is not available to install on this OS".into());
    }
    if crate::catalog::local(&game.installations) {
        return Err("This game is already installed on this OS".into());
    }
    if let Some(action) = &game.install
        && action.client == "Ferestre"
        && !matches!(&action.target, ActionTarget::Command { args, .. }
            if matches!(args.as_slice(), [.., operation, id]
                if operation == "install" && id == &game.id))
    {
        return Err("Refresh the Xbox library to install this game".into());
    }
    Ok(())
}

pub fn can_install(game: &LibraryGame) -> bool {
    check_install(game).is_ok()
        && game
            .install
            .as_ref()
            .is_some_and(|action| match &action.target {
                ActionTarget::Steam { .. } => game.store == "steam",
                ActionTarget::Command { .. } => matches!(
                    (game.store.as_str(), action.client.as_str()),
                    ("epic", "Legendary")
                        | ("epic_v2", "Epic v2")
                        | ("gog", "GOG" | "gogdl")
                        | ("xbox", "Ferestre")
                ),
                ActionTarget::Url { .. } => false,
            })
}

pub(crate) fn background_uninstall(game: &LibraryGame) -> bool {
    game.uninstall
        .as_ref()
        .is_some_and(|action| match &action.target {
            ActionTarget::Steam { .. } => game.store == "steam",
            ActionTarget::Command { .. } => matches!(
                (game.store.as_str(), action.client.as_str()),
                ("epic", "Legendary") | ("gog", "GOG" | "gogdl") | ("xbox", "Ferestre" | "Xbox")
            ),
            ActionTarget::Url { .. } => false,
        })
}

pub fn library_handoff_allowed(game: &LibraryGame) -> bool {
    !matches!(game.store.as_str(), "sideload" | "emulated")
        && game.client != "Ferestre"
        && game
            .library
            .as_ref()
            .is_none_or(|action| action.client != "Ferestre")
}

fn library_action(game: &LibraryGame) -> Result<GameAction, String> {
    if !library_handoff_allowed(game) {
        return Err("Manage this Xbox game in Raesir".into());
    }
    if !game.client_os.contains(&Os::host()) {
        return Err("This game's client library is on another OS".into());
    }
    if let Some(action) = &game.library {
        return Ok(action.clone());
    }
    let id = crate::catalog::encode(&game.id);
    let address = match game.store.as_str() {
        "steam" => format!("steam://nav/games/details/{id}"),
        "ubisoft" => format!("uplay://open/game/{id}"),
        "ea" => "origin2://library/open".into(),
        "epic" | "epic_v2" => "com.epicgames.launcher://store/library".into(),
        "xbox" => "ms-xbox://".into(),
        _ => return Err("This client does not expose its library".into()),
    };
    if let Some(mut action) = game.launch.as_ref().or(game.install.as_ref()).cloned()
        && let ActionTarget::Command { args, .. } = &mut action.target
        && let Some(arg) = args.iter_mut().find(|s| {
            ["origin2://", "uplay://", "com.epicgames.launcher://"]
                .iter()
                .any(|prefix| s.starts_with(prefix))
        })
    {
        *arg = address;
        return Ok(action);
    }
    if cfg!(windows) || game.store == "steam" {
        return Ok(crate::catalog::url(&game.client, address));
    }
    let desktop = match game.client.as_str() {
        "Heroic" => "heroic",
        "Epic" | "Epic Preview" | "Epic v2" => "epic",
        "Lutris" => "lutris",
        "Bottles" => "bottles",
        "Xodus Nexus" | "Nexus" => "nexus",
        _ => return Err("No client library navigation is available on this OS".into()),
    };
    let (program, args) = crate::discovery::desktop_command(desktop)
        .ok_or("The client could not be found on this OS")?;
    Ok(crate::catalog::command(&game.client, program, args))
}

pub fn dispatch(target: &ActionTarget) -> Result<(), String> {
    dispatch_with_visibility(target, false)
}

pub(crate) fn dispatch_background(target: &ActionTarget) -> Result<(), String> {
    dispatch_with_visibility(target, true)
}

fn dispatch_with_visibility(target: &ActionTarget, hide: bool) -> Result<(), String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Client actions are disabled in this diagnostic profile".into());
    }
    ensure_prefix_dirs(target);
    let mut command = match target {
        ActionTarget::Url { url } if !hide => return open_url(url),
        _ => client_command(target, hide)?,
    };
    command.stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not open the client: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Run a client command in the background and wait for it, so its failure
/// reaches the user instead of disappearing with a detached process.
pub fn run_to_completion(target: &ActionTarget) -> Result<(), String> {
    ensure_prefix_dirs(target);
    let mut command = client_command(target, true)?;
    command.stderr(Stdio::piped());
    let output = command
        .output()
        .map_err(|e| format!("Could not start the client: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(failure_reason(stderr.lines(), output.status))
}

/// How long a launch is watched for a client that gives up before the game
/// starts. A launch still running after this is left to the game.
const LAUNCH_GRACE: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonitoredLaunch {
    Running,
    FastExit {
        exit_code: Option<i32>,
        elapsed_ms: u64,
        log: String,
    },
}

/// Start a tuned command, stream stderr/stdout into `log_path`, launch optional
/// companion programs, run `post_launch_script` when the game exits, and return
/// `FastExit` if the process terminates quickly (`< fast_exit_window`).
pub fn launch_monitored(
    target: &ActionTarget,
    log_path: &std::path::Path,
    fast_exit_window: Duration,
    companions: &[crate::launch_tuning::CompanionProgram],
    post_launch_script: Option<String>,
) -> Result<MonitoredLaunch, String> {
    #[cfg(target_os = "linux")]
    {
        match crate::runtime::prepare_proton_launch(target)? {
            crate::runtime::PreparedLaunch::Direct(prepared) => {
                launch_monitored_direct(
                    &prepared,
                    log_path,
                    fast_exit_window,
                    companions,
                    post_launch_script,
                )
            }
            crate::runtime::PreparedLaunch::ReusedContainer {
                target: enter_target,
                fallback,
                compat,
            } => {
                match launch_monitored_direct(
                    &enter_target,
                    log_path,
                    fast_exit_window,
                    companions,
                    post_launch_script.clone(),
                ) {
                    Ok(MonitoredLaunch::FastExit { exit_code, .. })
                        if exit_code.is_some_and(|code| code != 0)
                            && crate::runtime::reused_container_gone(&compat) =>
                    {
                        launch_monitored_direct(
                            &fallback,
                            log_path,
                            fast_exit_window,
                            companions,
                            post_launch_script,
                        )
                    }
                    Err(_) if crate::runtime::reused_container_gone(&compat) => {
                        launch_monitored_direct(
                            &fallback,
                            log_path,
                            fast_exit_window,
                            companions,
                            post_launch_script,
                        )
                    }
                    other => other,
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    launch_monitored_direct(target, log_path, fast_exit_window, companions, post_launch_script)
}

fn launch_monitored_direct(
    target: &ActionTarget,
    log_path: &std::path::Path,
    fast_exit_window: Duration,
    companions: &[crate::launch_tuning::CompanionProgram],
    post_launch_script: Option<String>,
) -> Result<MonitoredLaunch, String> {
    ensure_prefix_dirs(target);
    let mut command = client_command(target, false)?;
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let env_for_hooks = match target {
        ActionTarget::Command { env, .. } => env.clone(),
        _ => Default::default(),
    };
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start the game: {e}"))?;
    let started = Instant::now();
    let companion_children = crate::launch_tuning::spawn_companions(companions, &env_for_hooks);

    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let log_file = std::fs::File::create(log_path)
        .ok()
        .map(|f| Arc::new(Mutex::new(f)));
    let buffer = Arc::new(Mutex::new(VecDeque::<String>::new()));

    let spawn_reader = |stream: Box<dyn std::io::Read + Send>,
                        buffer: Arc<Mutex<VecDeque<String>>>,
                        log_file: Option<Arc<Mutex<std::fs::File>>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            use std::io::Write;
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Some(file) = &log_file
                    && let Ok(mut guard) = file.lock()
                {
                    let _ = writeln!(guard, "{line}");
                }
                let mut guard = buffer.lock().unwrap_or_else(|p| p.into_inner());
                if guard.len() >= 512 {
                    guard.pop_front();
                }
                guard.push_back(line);
            }
            let _ = tx.send(());
        });
        rx
    };

    let stdout_rx = child
        .stdout
        .take()
        .map(|s| spawn_reader(Box::new(s), buffer.clone(), log_file.clone()));
    let stderr_rx = child
        .stderr
        .take()
        .map(|s| spawn_reader(Box::new(s), buffer.clone(), log_file.clone()));

    let deadline = started + fast_exit_window;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                for rx in [stdout_rx, stderr_rx].into_iter().flatten() {
                    let _ = rx.recv_timeout(Duration::from_millis(500));
                }
                let elapsed_ms = started.elapsed().as_millis() as u64;
                for mut comp in companion_children {
                    let _ = comp.kill();
                    let _ = comp.wait();
                }
                if let Some(script) = post_launch_script.as_deref() {
                    let _ = crate::launch_tuning::run_script(script, &env_for_hooks);
                }
                let log = buffer
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                return Ok(MonitoredLaunch::FastExit {
                    exit_code: status.code(),
                    elapsed_ms,
                    log,
                });
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => break,
        }
    }

    std::thread::spawn(move || {
        let _ = child.wait();
        for mut comp in companion_children {
            let _ = comp.kill();
            let _ = comp.wait();
        }
        if let Some(script) = post_launch_script.as_deref() {
            let _ = crate::launch_tuning::run_script(script, &env_for_hooks);
        }
    });
    Ok(MonitoredLaunch::Running)
}

/// Start a game through its client and watch the first moments of the launch,
/// so a client that refuses to start the game reports why.
pub fn launch_watched(target: &ActionTarget) -> Result<(), String> {
    launch_watched_for(target, LAUNCH_GRACE)
}

fn launch_watched_for(target: &ActionTarget, grace: Duration) -> Result<(), String> {
    ensure_prefix_dirs(target);
    let mut command = client_command(target, false)?;
    command.stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not open the client: {e}"))?;
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let (drained, finished) = mpsc::channel();
    if let Some(stderr) = child.stderr.take() {
        let tail = tail.clone();
        // Keeps draining for the whole session so the client never blocks on
        // a full pipe; only the last lines are kept.
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                let mut tail = tail.lock().unwrap_or_else(|p| p.into_inner());
                if tail.len() == 64 {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
            let _ = drained.send(());
        });
    }
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                // A helper the client started can keep the pipe open, so the
                // reader is given a moment rather than waited on.
                let _ = finished.recv_timeout(Duration::from_millis(500));
                let tail = tail.lock().unwrap_or_else(|p| p.into_inner());
                return Err(failure_reason(tail.iter().map(String::as_str), status));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => break,
        }
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The line that explains a failed client command: Ferestre's `!!` error with
/// its causes, or else the last thing the client printed.
fn failure_reason<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    status: std::process::ExitStatus,
) -> String {
    let lines: Vec<&str> = lines.into_iter().collect();
    let reason = if let Some(start) = lines.iter().rposition(|line| line.starts_with("!! ")) {
        let causes = lines[start + 1..]
            .iter()
            .take_while(|line| line.starts_with("   ") && !line.trim().is_empty())
            .map(|line| line.trim());
        std::iter::once(lines[start].trim_start_matches("!! ").trim())
            .chain(causes)
            .collect::<Vec<_>>()
            .join(": ")
    } else {
        lines
            .iter()
            .map(|line| line.trim())
            .rfind(|line| !line.is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    if reason.is_empty() {
        format!("The client exited with {status}")
    } else {
        reason.chars().take(300).collect()
    }
}

fn ensure_prefix_dirs(target: &ActionTarget) {
    let ActionTarget::Command { args, env, .. } = target else {
        return;
    };
    let mut dirs_to_create = Vec::new();
    if let Some(compat) = env.get("STEAM_COMPAT_DATA_PATH").filter(|p| !p.trim().is_empty()) {
        dirs_to_create.push(std::path::PathBuf::from(compat));
    }
    for arg in args {
        if let Some(compat) = arg
            .strip_prefix("--env=STEAM_COMPAT_DATA_PATH=")
            .filter(|p| !p.trim().is_empty())
        {
            dirs_to_create.push(std::path::PathBuf::from(compat));
        }
    }
    if let Some(prefix) = env.get("WINEPREFIX").filter(|p| !p.trim().is_empty()) {
        let path = std::path::Path::new(prefix);
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            dirs_to_create.push(parent.to_path_buf());
        }
    }
    for dir in dirs_to_create {
        let _ = std::fs::create_dir_all(dir);
    }
}

fn client_command(target: &ActionTarget, hide: bool) -> Result<Command, String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Client actions are disabled in this diagnostic profile".into());
    }
    let ActionTarget::Command {
        program,
        args,
        env,
        cwd,
    } = target
    else {
        return Err(match target {
            ActionTarget::Steam { .. } => {
                "Steam installation requests must be handled by the launcher"
            }
            _ => "This action requires a desktop link",
        }
        .into());
    };
    if program.trim().is_empty() || program.contains(['\0', '\r', '\n']) {
        return Err("Invalid client executable".into());
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if let Some(path) = cwd {
        command.current_dir(path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
        if hide {
            command.show_window(0); // SW_HIDE
        }
    }
    #[cfg(not(windows))]
    let _ = hide;
    Ok(command)
}

pub fn open_url(url: &str) -> Result<(), String> {
    let scheme = url.split(':').next().unwrap_or("");
    if ![
        "https",
        "steam",
        "uplay",
        "origin",
        "origin2",
        "heroic",
        "com.epicgames.launcher",
        "ms-settings",
        "ms-xbox",
    ]
    .contains(&scheme)
        || url.contains(['\0', '\r', '\n'])
    {
        return Err("Unsupported client link".into());
    }
    #[cfg(target_os = "linux")]
    if let Some(result) = portal_open(url) {
        return result;
    }
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(not(windows))]
    let mut command = Command::new("xdg-open");
    command.arg(url);
    check_opener(&mut command)
}

fn check_opener(command: &mut Command) -> Result<(), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not open the link: {e}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "The system could not open this link ({status}). Check your default browser or client association."
                ))
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_os = "linux")]
fn portal_open(url: &str) -> Option<Result<(), String>> {
    use zbus::blocking::{Proxy, connection::Builder};
    let connection = Builder::session()
        .ok()?
        .method_timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;
    let portal = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.OpenURI",
    )
    .ok()?;
    portal.get_property::<u32>("version").ok()?;
    Some(portal_request(&connection, url))
}

#[cfg(target_os = "linux")]
fn portal_request(connection: &zbus::blocking::Connection, url: &str) -> Result<(), String> {
    use std::collections::HashMap;
    use zbus::{
        blocking::Proxy,
        zvariant::{OwnedObjectPath, OwnedValue, Value},
    };
    let sender = connection
        .unique_name()
        .ok_or("Desktop connection has no identity")?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/raesir");
    let request = Proxy::new(
        connection,
        "org.freedesktop.portal.Desktop",
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .map_err(|e| e.to_string())?;
    let mut signals = request
        .receive_signal("Response")
        .map_err(|e| e.to_string())?;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = signals
            .next()
            .ok_or("Desktop portal disconnected".to_owned())
            .and_then(|message| {
                message
                    .body()
                    .deserialize::<(u32, HashMap<String, OwnedValue>)>()
                    .map(|v| v.0)
                    .map_err(|e| e.to_string())
            });
        let _ = send.send(result);
    });
    let portal = Proxy::new(
        connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.OpenURI",
    )
    .map_err(|e| e.to_string())?;
    let options = HashMap::from([("handle_token", Value::from("raesir"))]);
    let opened: zbus::Result<OwnedObjectPath> = portal.call("OpenURI", &("", url, options));
    let result = match opened {
        Err(e) => Err(format!("Could not open the link through your desktop: {e}")),
        Ok(handle) if handle.as_str() != path => Err("Desktop portal returned an unexpected request".into()),
        Ok(_) => match receive.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(0)) => Ok(()),
            Ok(Ok(1)) => Err("Opening the link was cancelled".into()),
            Ok(Ok(_)) => Err("Your desktop could not open this link. Check its default browser or client association.".into()),
            Ok(Err(e)) => Err(e),
            Err(_) => { let _: zbus::Result<()> = request.call("Close", &()); Err("The desktop did not finish opening the link".into()) }
        }
    };
    let _ = connection.clone().close();
    result
}

pub fn support(project: &str) -> Result<(), String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Client actions are disabled in this diagnostic profile".into());
    }
    let url = match project {
        "ferestre" => "https://github.com/Chipi-Chapa-Corp/ferestre",
        "nexus" => "https://github.com/domsvoboda/xodus-nexus",
        _ => return Err("Unknown support project".into()),
    };
    dispatch(&ActionTarget::Url { url: url.into() })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn watched_launches_report_early_failures_and_leave_running_games_alone() {
        let shell = |script: &str| ActionTarget::Command {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            env: Default::default(),
            cwd: None,
        };
        let grace = Duration::from_secs(5);
        assert_eq!(
            launch_watched_for(
                &shell("echo ':: starting' >&2; echo '!! RuneScape is not installed' >&2; echo '   download it first' >&2; exit 1"),
                grace
            ),
            Err("RuneScape is not installed: download it first".into())
        );
        let started = Instant::now();
        assert_eq!(launch_watched_for(&shell("sleep 3"), Duration::from_millis(300)), Ok(()));
        assert!(started.elapsed() < Duration::from_secs(2));
        // A helper holding stderr open must not hold up the report.
        let started = Instant::now();
        assert_eq!(
            launch_watched_for(&shell("(sleep 3 &) ; echo 'gave up' >&2; exit 2"), grace),
            Err("gave up".into())
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn waited_client_commands_report_their_last_error_line() {
        let shell = |script: &str| ActionTarget::Command {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            env: Default::default(),
            cwd: None,
        };
        assert_eq!(run_to_completion(&shell("exit 0")), Ok(()));
        assert_eq!(
            run_to_completion(&shell(
                "echo noise >&2; echo 'title is running' >&2; exit 3"
            )),
            Err("title is running".into())
        );
        assert!(
            run_to_completion(&shell("exit 4"))
                .unwrap_err()
                .contains("exit status: 4")
        );
    }

    #[cfg(unix)]
    #[test]
    fn monitored_launch_captures_fast_exit_logs_and_runs_post_script() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("launch.log");
        let post_marker = dir.path().join("post.txt");
        let post_script = dir.path().join("post.sh");
        std::fs::write(
            &post_script,
            format!("#!/bin/sh\necho done > '{}'\n", post_marker.display()),
        )
        .unwrap();
        let target = ActionTarget::Command {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "echo '0024:err:module:import_dll Library MSVCP140.dll (which is needed by L\"C:\\\\game.exe\") not found' >&2; exit 1".into(),
            ],
            env: Default::default(),
            cwd: None,
        };
        let outcome = launch_monitored(
            &target,
            &log_path,
            Duration::from_secs(5),
            &[],
            Some(post_script.to_string_lossy().into_owned()),
        )
        .unwrap();
        let MonitoredLaunch::FastExit {
            exit_code,
            elapsed_ms,
            log,
        } = outcome
        else {
            panic!("expected fast exit");
        };
        assert_eq!(exit_code, Some(1));
        assert!(elapsed_ms < 5000);
        assert!(log.contains("MSVCP140.dll"));
        assert!(std::fs::read_to_string(&log_path).unwrap().contains("MSVCP140.dll"));
        assert_eq!(std::fs::read_to_string(&post_marker).unwrap().trim(), "done");
    }

    use super::*;

    #[test]
    fn old_ferestre_library_handoffs_cannot_open_the_launcher() {
        let mut game = crate::catalog::entry("xbox", "9NTESTGAME01", "Fixture", vec![], "fixture");
        game.in_library = true;
        game.client_os.push(Os::host());
        let old_handoff =
            crate::catalog::command("Ferestre", "/fixture/ferestre.AppImage".into(), vec![]);
        game.library = Some(old_handoff.clone());
        game.install = Some(old_handoff);
        assert!(library_action(&game).is_err());
        assert!(!can_install(&game));

        game.install = Some(crate::catalog::command(
            "Ferestre",
            "/fixture/ferestre".into(),
            vec!["install".into(), game.id.clone()],
        ));
        assert!(can_install(&game));
    }

    #[test]
    fn epic_v2_command_actions_are_installable_until_installed() {
        let mut game = crate::catalog::entry("epic_v2", "BusSim21", "Bus Simulator 21", vec![], "fixture");
        game.in_library = true;
        game.client = "Epic v2".into();
        game.client_os.push(Os::host());
        game.install = Some(crate::catalog::command(
            "Epic v2",
            "/fixture/EpicGamesLauncher.AppImage".into(),
            vec!["com.epicgames.launcher://apps/ns%3Aitem%3ABusSim21?action=installer".into()],
        ));
        assert!(can_install(&game));

        game.installations.push(crate::model::Installation {
            library: "fixture".into(),
            path: "/tmp/bussim".into(),
            os: Os::host(),
            state: "installed".into(),
            last_seen: 0,
        });
        assert!(!can_install(&game));
    }

    #[test]
    fn native_steam_action_must_match_the_selected_game_and_operation() {
        let mut game = crate::catalog::entry("steam", "42", "Game", vec![], "fixture");
        game.in_library = true;
        game.client_os.push(Os::host());
        let mut report = Report {
            host_os: Os::host(),
            games: vec![],
            libraries: vec![],
            volumes: vec![],
            linux_systems: vec![],
            warnings: vec![],
            owned_account: None,
            owned_source: String::new(),
            epic: Default::default(),
            ea: Default::default(),
            catalog: vec![game],
            scanned_at: 0,
        };
        let key = report.catalog[0].key.clone();
        for (appid, operation, allowed) in [
            (43, crate::steam_control::Operation::Install, false),
            (42, crate::steam_control::Operation::Uninstall, false),
            (42, crate::steam_control::Operation::Install, true),
        ] {
            report.catalog[0].install = Some(GameAction {
                client: "Steam".into(),
                note: None,
                target: ActionTarget::Steam {
                    root: "/fixture".into(),
                    appid,
                    operation,
                },
            });
            assert_eq!(resolve(&report, &key, "install").is_ok(), allowed);
        }
    }

    #[test]
    fn explicit_wargaming_library_handoff_keeps_runner_and_checks_host_os() {
        let mut game = crate::catalog::entry(
            "wargaming",
            "WOT.EU.PRODUCTION",
            "World of Tanks",
            vec![],
            "fixture",
        );
        game.in_library = true;
        game.library = Some(crate::catalog::command(
            "Wargaming Game Center",
            "fixture-runner".into(),
            vec!["wgc_api.exe".into(), "--open".into()],
        ));
        assert!(library_action(&game).is_err());
        game.client_os.push(Os::host());
        assert!(
            matches!(library_action(&game).unwrap().target, ActionTarget::Command { program, args, .. }
            if program == "fixture-runner" && args == ["wgc_api.exe", "--open"])
        );
        game.install = game.library.clone();
        assert!(!can_install(&game));
        game.client_os.clear();
        assert!(!can_install(&game));
        assert!(library_action(&game).is_err());
    }

    #[test]
    fn install_requires_local_membership_and_no_completed_local_install() {
        let mut game = crate::catalog::entry("steam", "42", "Game", vec![], "fixture");
        assert!(!can_install(&game));
        game.in_library = true;
        game.client_os = vec![Os::Unknown];
        assert!(!can_install(&game));
        let foreign = if Os::host() == Os::Linux {
            Os::Windows
        } else {
            Os::Linux
        };
        game.client_os = vec![foreign];
        assert!(!can_install(&game));
        game.client_os.push(Os::host());
        game.install = Some(crate::catalog::url("Steam", "steam://install/42".into()));
        assert!(!can_install(&game));
        game.install = Some(GameAction {
            client: "Steam".into(),
            note: None,
            target: ActionTarget::Steam {
                root: "/fixture".into(),
                appid: 42,
                operation: crate::steam_control::Operation::Install,
            },
        });
        assert!(can_install(&game));

        game.installations.push(Installation {
            library: "fixture".into(),
            path: "/fixture".into(),
            os: foreign,
            state: "installed".into(),
            last_seen: 0,
        });
        assert!(can_install(&game));
        game.installations[0].os = Os::host();
        for state in ["incomplete", "unavailable", "files_missing"] {
            game.installations[0].state = state.into();
            assert!(can_install(&game), "{state}");
        }
        for state in ["installed", "external"] {
            game.installations[0].state = state.into();
            assert!(!can_install(&game), "{state}");
            assert!(
                check_install(&game)
                    .unwrap_err()
                    .contains("already installed")
            );
        }
        game.installations.clear();
        game.in_library = false;
        assert!(!can_install(&game));
    }

    #[test]
    fn old_graphical_mutations_are_unavailable() {
        let mut game = crate::catalog::entry("ubisoft", "42", "Game", vec![], "fixture");
        game.in_library = true;
        game.client_os.push(Os::host());
        let client = crate::catalog::command(
            "Proton",
            "proton".into(),
            vec!["uplay://open/game/42".into()],
        );
        game.install = Some(client.clone());
        game.uninstall = Some(client);
        assert!(!can_install(&game));
        assert!(!background_uninstall(&game));
    }

    #[test]
    fn library_navigation_never_launches_a_game_and_keeps_its_runtime() {
        let mut game = crate::catalog::entry("steam", "42", "Game", vec![], "fixture");
        game.client_os.push(Os::host());
        assert!(
            matches!(library_action(&game).unwrap().target, ActionTarget::Url { url } if url == "steam://nav/games/details/42")
        );
        game.store = "ubisoft".into();
        game.launch = Some(crate::catalog::command(
            "Proton",
            "proton".into(),
            vec![
                "run".into(),
                "UbisoftConnect.exe".into(),
                "uplay://launch/42".into(),
            ],
        ));
        assert!(
            matches!(library_action(&game).unwrap().target, ActionTarget::Command { args, .. } if args == ["run", "UbisoftConnect.exe", "uplay://open/game/42"])
        );
        game.client_os.clear();
        assert!(library_action(&game).unwrap_err().contains("another OS"));
    }
    #[test]
    fn windows_silent_client_launch_targets_add_background_flags_for_ubisoft_and_ea() {
        let dir = tempfile::tempdir().unwrap();
        let ubisoft_dir = dir.path().join("Ubisoft");
        let ea_dir = dir.path().join("EA");
        std::fs::create_dir_all(&ubisoft_dir).unwrap();
        std::fs::create_dir_all(&ea_dir).unwrap();
        let ubisoft_connect = ubisoft_dir.join("UbisoftConnect.exe");
        let ea_launcher = ea_dir.join("EALauncher.exe");
        std::fs::write(&ubisoft_connect, b"").unwrap();
        std::fs::write(&ea_launcher, b"").unwrap();

        let ubisoft = silent_client_launch_target(
            "Ubisoft Connect",
            "uplay://launch/42",
            std::slice::from_ref(&ubisoft_dir),
        )
        .unwrap();
        assert!(matches!(
            ubisoft,
            ActionTarget::Command { program, args, .. }
                if program == ubisoft_connect.to_string_lossy()
                    && args == ["-uplay_silent", "uplay://launch/42"]
        ));

        let upc = ubisoft_dir.join("upc.exe");
        std::fs::write(&upc, b"").unwrap();
        let preferred = silent_client_launch_target(
            "Ubisoft Connect",
            "uplay://launch/42",
            std::slice::from_ref(&ubisoft_dir),
        )
        .unwrap();
        assert!(matches!(
            preferred,
            ActionTarget::Command { program, args, .. }
                if program == upc.to_string_lossy()
                    && args == ["-uplay_silent", "uplay://launch/42"]
        ));

        let ea = silent_client_launch_target(
            "EA app",
            "origin2://game/launch?offerIds=1&autoDownload=0",
            std::slice::from_ref(&ea_dir),
        )
        .unwrap();
        assert!(matches!(
            ea,
            ActionTarget::Command { program, args, .. }
                if program == ea_launcher.to_string_lossy()
                    && args == ["--silent", "origin2://game/launch?offerIds=1&autoDownload=0"]
        ));

        let ea_desktop = ea_dir.join("EADesktop.exe");
        std::fs::write(&ea_desktop, b"").unwrap();
        let ea_preferred = silent_client_launch_target(
            "EA app",
            "origin2://game/launch?offerIds=1&autoDownload=0",
            std::slice::from_ref(&ea_dir),
        )
        .unwrap();
        assert!(matches!(
            ea_preferred,
            ActionTarget::Command { program, args, .. }
                if program == ea_desktop.to_string_lossy()
                    && args == ["--silent", "origin2://game/launch?offerIds=1&autoDownload=0"]
        ));

        assert!(
            silent_client_launch_target("Epic", "com.epicgames.launcher://apps/x", &[ea_dir])
                .is_none()
        );
    }

    #[test]
    fn untrusted_schemes_and_newlines_never_reach_a_shell() {
        for url in [
            "file:///tmp/program",
            "javascript:alert(1)",
            "https://example.com\ncommand",
        ] {
            assert!(dispatch(&ActionTarget::Url { url: url.into() }).is_err());
        }
    }
    #[cfg(unix)]
    #[test]
    fn opener_failures_reach_the_user_instead_of_reporting_success() {
        let mut failed = Command::new("/bin/sh");
        failed.args(["-c", "exit 42"]);
        assert!(
            check_opener(&mut failed)
                .unwrap_err()
                .contains("default browser")
        );
        let mut accepted = Command::new("/bin/sh");
        accepted.args(["-c", "exit 0"]);
        assert!(check_opener(&mut accepted).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn private_portal_opens_exact_store_url_and_reports_cancellation_and_failure() {
        use std::{
            collections::HashMap,
            io::{BufRead, BufReader},
            sync::{
                Arc,
                atomic::{AtomicU32, Ordering},
            },
        };
        use zbus::{
            blocking::connection::Builder,
            zvariant::{OwnedObjectPath, OwnedValue},
        };
        struct Daemon(std::process::Child);
        impl Drop for Daemon {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut daemon = Daemon(
            Command::new("/usr/bin/dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut address = String::new();
        BufReader::new(daemon.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let response = Arc::new(AtomicU32::new(0));
        struct Portal {
            response: Arc<AtomicU32>,
        }
        #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
        impl Portal {
            #[zbus(property, name = "version")]
            fn version(&self) -> u32 {
                3
            }
            #[zbus(name = "OpenURI")]
            async fn open_uri(
                &self,
                parent: &str,
                uri: &str,
                options: HashMap<String, OwnedValue>,
                #[zbus(header)] header: zbus::message::Header<'_>,
                #[zbus(connection)] connection: &zbus::Connection,
            ) -> zbus::fdo::Result<OwnedObjectPath> {
                assert_eq!(parent, "");
                assert_eq!(
                    uri,
                    "https://store.steampowered.com/app/10/?a=1&b=two%20words"
                );
                assert_eq!(
                    options
                        .get("handle_token")
                        .and_then(|v| <&str>::try_from(v).ok()),
                    Some("raesir")
                );
                let sender = header
                    .sender()
                    .unwrap()
                    .as_str()
                    .trim_start_matches(':')
                    .replace('.', "_");
                let path =
                    format!("/org/freedesktop/portal/desktop/request/{sender}/raesir");
                connection
                    .emit_signal(
                        None::<&str>,
                        path.as_str(),
                        "org.freedesktop.portal.Request",
                        "Response",
                        &(
                            self.response.load(Ordering::SeqCst),
                            HashMap::<String, OwnedValue>::new(),
                        ),
                    )
                    .await
                    .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
                Ok(OwnedObjectPath::try_from(path).unwrap())
            }
        }
        let _server = Builder::address(address.trim())
            .unwrap()
            .name("org.freedesktop.portal.Desktop")
            .unwrap()
            .serve_at(
                "/org/freedesktop/portal/desktop",
                Portal {
                    response: response.clone(),
                },
            )
            .unwrap()
            .build()
            .unwrap();
        for code in [0, 1, 2] {
            response.store(code, Ordering::SeqCst);
            let client = Builder::address(address.trim()).unwrap().build().unwrap();
            let result = portal_request(
                &client,
                "https://store.steampowered.com/app/10/?a=1&b=two%20words",
            );
            match code {
                0 => assert!(result.is_ok(), "{result:?}"),
                1 => assert!(result.unwrap_err().contains("cancelled")),
                _ => assert!(result.unwrap_err().contains("default browser")),
            }
        }
    }

    #[test]
    fn ensure_prefix_dirs_creates_missing_proton_compatdata_and_wineprefix_parent() {
        let dir = tempfile::tempdir().unwrap();
        let compat = dir.path().join("prefixes/wargaming_WOT_EU_PRODUCTION");
        let flatpak_compat = dir.path().join("custom_flatpak_compat");
        let wine_pfx = dir.path().join("wine_root/game_pfx");

        let direct = ActionTarget::Command {
            program: "/proton".into(),
            args: vec![],
            env: std::collections::BTreeMap::from([
                (
                    "STEAM_COMPAT_DATA_PATH".into(),
                    compat.to_string_lossy().into_owned(),
                ),
                (
                    "WINEPREFIX".into(),
                    wine_pfx.to_string_lossy().into_owned(),
                ),
            ]),
            cwd: None,
        };
        ensure_prefix_dirs(&direct);
        assert!(compat.is_dir());
        assert!(dir.path().join("wine_root").is_dir());

        let flatpak = ActionTarget::Command {
            program: "/app/bin/flatpak".into(),
            args: vec![
                "run".into(),
                format!("--env=STEAM_COMPAT_DATA_PATH={}", flatpak_compat.display()),
                "com.valvesoftware.Steam".into(),
            ],
            env: std::collections::BTreeMap::new(),
            cwd: None,
        };
        ensure_prefix_dirs(&flatpak);
        assert!(flatpak_compat.is_dir());
    }
}
