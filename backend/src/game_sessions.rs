//! Identifies local game processes by their executable and installation, not by
//! their display name or by the lifetime of a launcher handoff.
use crate::model::{ActionTarget, LibraryGame, Os};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

pub mod history;
pub mod stats;

pub use chrono::NaiveDate;
pub use history::{
    ActiveSession, CHECKPOINT_INTERVAL_SECONDS, PlaySession, SESSION_LOG_VERSION, SessionLog,
    SessionStore, YearlyGoal,
};
pub use stats::{
    GamePlaytime, GameSessionHistory, GoalProgress, Milestone, PeriodStats, StatsPeriod,
    StreakSummary, StoreShare, TimeBucket, YearInReview, aggregate_period, available_years,
    compute_milestones,
    compute_streaks, date_from_unix, date_year, format_duration, format_hours,
    format_session_timestamp, game_history, period_bounds, split_session_by_day, today_utc,
    year_in_review,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessId {
    pid: u32,
    started: u64,
}

impl ProcessId {
    pub const fn pid(self) -> u32 {
        self.pid
    }
}

#[derive(Serialize)]
struct Target<'a> {
    key: &'a str,
    roots: Vec<&'a Path>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exact_paths: Vec<&'a Path>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    match_args: Vec<&'a str>,
}

fn is_broad_sideload_dir(path: &Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    if let Some(home) = crate::platform::home()
        && (path == home
            || path == home.join("Downloads")
            || path == home.join("Desktop")
            || path == home.join("Applications")
            || path == home.join(".local/bin"))
    {
        return true;
    }
    matches!(
        path.to_str(),
        Some("/bin" | "/usr/bin" | "/usr/local/bin" | "/opt")
    )
}

impl<'a> Target<'a> {
    fn new(game: &'a LibraryGame) -> Self {
        if game.store == "emulated" {
            let match_args = game
                .installations
                .iter()
                .filter(|install| {
                    install.os == Os::host()
                        && matches!(install.state.as_str(), "installed" | "external")
                })
                .map(|install| install.path.as_str())
                .filter(|path| !path.is_empty())
                .collect();
            return Self {
                key: &game.key,
                roots: Vec::new(),
                exact_paths: Vec::new(),
                match_args,
            };
        }
        let mut exact_paths = Vec::new();
        if game.store == "sideload"
            && let Some(action) = &game.launch
            && let ActionTarget::Command { program, args, .. } = &action.target
        {
            let program_name = Path::new(program)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(program);
            let candidate = if matches!(program_name, "sh" | "bash" | "wine" | "umu-run")
                && let Some(first) = args.first()
            {
                Path::new(first.as_str())
            } else {
                Path::new(program.as_str())
            };
            if candidate.is_absolute() {
                exact_paths.push(candidate);
            }
        }
        let roots = game
            .installations
            .iter()
            .filter(|install| {
                install.os == Os::host()
                    && matches!(install.state.as_str(), "installed" | "external")
            })
            .map(|install| Path::new(&install.path))
            .filter(|path| {
                path.is_absolute()
                    && path.parent().is_some()
                    && (game.store != "sideload" || !is_broad_sideload_dir(path))
            })
            .collect();
        Self {
            key: &game.key,
            roots,
            exact_paths,
            match_args: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.roots.is_empty() && self.exact_paths.is_empty() && self.match_args.is_empty()
    }
}

pub fn running<'a>(
    games: impl Iterator<Item = &'a LibraryGame>,
) -> Result<HashMap<String, Vec<ProcessId>>, String> {
    let targets: Vec<_> = games
        .map(Target::new)
        .filter(|target| !target.is_empty())
        .collect();
    if targets.is_empty() {
        return Ok(HashMap::new());
    }
    platform::running(&targets)
}

pub fn quit(game: &LibraryGame, processes: &[ProcessId]) -> Result<(), String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Game actions are disabled in this diagnostic profile".into());
    }
    let target = Target::new(game);
    if target.is_empty() || processes.is_empty() {
        return Err("There is no confirmed local game process to quit".into());
    }
    platform::quit(&target, processes)
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn quit_ignores_stale_process_ids_and_keeps_other_games_running() {
    use crate::model::Installation;
    use std::{
        fs,
        process::Child,
        time::{Duration, Instant},
    };

    struct Fixture(Child);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game");
    let other = dir.path().join("game backup");
    fs::create_dir(&path).unwrap();
    fs::create_dir(&other).unwrap();
    let mut child = Fixture(crate::test_process::spawn(&path.join("game")));
    let mut unrelated = Fixture(crate::test_process::spawn(&other.join("game")));
    let game = crate::catalog::entry(
        "steam",
        "1",
        "Fixture",
        vec![Installation {
            library: "fixture".into(),
            path: path.to_str().unwrap().into(),
            os: Os::Linux,
            state: "installed".into(),
            last_seen: 0,
        }],
        "fixture",
    );
    let processes = &running(std::iter::once(&game)).unwrap()[&game.key];
    assert_eq!(processes.len(), 1);
    let id = processes[0];
    assert_eq!(id.pid, child.0.id());
    quit(
        &game,
        &[ProcessId {
            started: id.started + 1,
            ..id
        }],
    )
    .unwrap();
    assert!(child.0.try_wait().unwrap().is_none());
    quit(&game, &[id]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(child.0.try_wait().unwrap().is_some());
    assert!(unrelated.0.try_wait().unwrap().is_none());
    assert!(running(std::iter::once(&game)).unwrap().is_empty());

    // Wine uses the runtime's Unix executable but reports the game's DOS path
    // as argv[0]. Exercise that path without requiring a Wine installation.
    use std::os::unix::process::CommandExt;
    let exe = path.join("game.exe");
    let loader = dir.path().join("wine64-preloader");
    fs::hard_link(path.join("game"), &exe).unwrap();
    fs::hard_link(path.join("game"), &loader).unwrap();
    let wine = Fixture(
        std::process::Command::new(&loader)
            .arg0(format!("Z:{}", exe.to_string_lossy().replace('/', "\\")))
            .spawn()
            .unwrap(),
    );
    let running = running(std::iter::once(&game)).unwrap();
    assert_eq!(running[&game.key][0].pid, wine.0.id());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn auxiliary_orphans_do_not_hold_a_game_open_and_relative_wine_maps_are_tracked_on_quit() {
    use crate::model::Installation;
    use std::{
        fs,
        os::unix::process::CommandExt,
        process::{Child, Command},
        time::{Duration, Instant},
    };

    struct Fixture(Child);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("World_of_Tanks_EU");
    let win64 = path.join("win64");
    fs::create_dir_all(&win64).unwrap();

    // Small helper binary that mmaps argv[1] so /proc/<pid>/maps mirrors Wine's PE mapping.
    let src = dir.path().join("mmap_proc.c");
    let loader = dir.path().join("wine64-preloader");
    fs::write(
        &src,
        "#include <fcntl.h>\n#include <sys/mman.h>\n#include <unistd.h>\n\
         int main(int argc, char **argv) {\n\
           if (argc > 1) {\n\
             int fd = open(argv[1], O_RDONLY);\n\
             if (fd >= 0) mmap(0, 4096, PROT_READ, MAP_PRIVATE, fd, 0);\n\
           }\n\
           for (;;) pause();\n\
         }\n",
    )
    .unwrap();
    assert!(
        Command::new("cc")
            .arg(&src)
            .arg("-o")
            .arg(&loader)
            .status()
            .unwrap()
            .success()
    );

    let main_exe = win64.join("WorldOfTanks.exe");
    let cef_browser = win64.join("cef_browser_process.exe");
    let cef_sub = win64.join("cef_subprocess.exe");
    fs::write(&main_exe, vec![0u8; 4096]).unwrap();
    fs::write(&cef_browser, vec![0u8; 4096]).unwrap();
    fs::write(&cef_sub, vec![0u8; 4096]).unwrap();

    let game = crate::catalog::entry(
        "wargaming",
        "WOT.EU.PRODUCTION",
        "World of Tanks",
        vec![Installation {
            library: "fixture".into(),
            path: path.to_str().unwrap().into(),
            os: Os::Linux,
            state: "installed".into(),
            last_seen: 0,
        }],
        "fixture",
    );

    // Spawn orphaned CEF helpers: one with relative argv[0] whose binary lives
    // in win64/ (not cwd), and one with a full DOS path.
    let mut browser = Fixture(
        Command::new(&loader)
            .arg0("cef_browser_process.exe")
            .arg(&cef_browser)
            .current_dir(&path)
            .spawn()
            .unwrap(),
    );
    let mut sub = Fixture(
        Command::new(&loader)
            .arg0(format!("Z:{}", cef_sub.to_string_lossy().replace('/', "\\")))
            .spawn()
            .unwrap(),
    );

    // Wait briefly so the child mmaps cef_browser_process.exe before querying.
    std::thread::sleep(Duration::from_millis(100));
    assert!(running(std::iter::once(&game)).unwrap().is_empty());

    // Once the primary executable runs, all three processes are tracked and quit together.
    let mut main_proc = Fixture(
        Command::new(&loader)
            .arg0(format!(
                "Z:{}",
                main_exe.to_string_lossy().replace('/', "\\")
            ))
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    let tracked = loop {
        let map = running(std::iter::once(&game)).unwrap();
        if let Some(procs) = map.get(&game.key)
            && procs.len() == 3
        {
            break procs.clone();
        }
        assert!(Instant::now() < deadline, "expected 3 tracked processes, got {map:?}");
        std::thread::sleep(Duration::from_millis(25));
    };
    let pids: Vec<u32> = tracked.iter().map(|p| p.pid).collect();
    assert!(pids.contains(&main_proc.0.id()));
    assert!(pids.contains(&browser.0.id()));
    assert!(pids.contains(&sub.0.id()));

    quit(&game, &tracked).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while (main_proc.0.try_wait().unwrap().is_none()
        || browser.0.try_wait().unwrap().is_none()
        || sub.0.try_wait().unwrap().is_none())
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(main_proc.0.try_wait().unwrap().is_some());
    assert!(browser.0.try_wait().unwrap().is_some());
    assert!(sub.0.try_wait().unwrap().is_some());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn emulated_roms_track_and_quit_by_rom_path_and_sideloaded_scripts_track_by_exact_path() {
    use crate::model::Installation;
    use std::{
        fs,
        process::{Child, Command},
        time::{Duration, Instant},
    };

    struct Fixture(Child);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let rom_a = dir.path().join("Zelda.nsp");
    let rom_b = dir.path().join("Mario.nsp");
    fs::write(&rom_a, b"rom-a").unwrap();
    fs::write(&rom_b, b"rom-b").unwrap();

    let mut proc_a = Fixture(
        Command::new("/bin/sh")
            .args([
                "-c",
                "sleep 30; true",
                "fake-emu",
                &format!("--exec={}", rom_a.display()),
            ])
            .spawn()
            .unwrap(),
    );
    let mut proc_b = Fixture(
        Command::new("/bin/sh")
            .args(["-c", "sleep 30; true", "fake-emu", &rom_b.to_string_lossy()])
            .spawn()
            .unwrap(),
    );

    let mut game_a = crate::catalog::entry(
        "emulated",
        "aaa",
        "Zelda",
        vec![Installation {
            library: "emulated:folder".into(),
            path: rom_a.to_string_lossy().into_owned(),
            os: Os::Linux,
            state: "installed".into(),
            last_seen: 0,
        }],
        "emulated:folder",
    );
    game_a.launch = Some(crate::catalog::command(
        "Eden",
        "/bin/sh".into(),
        vec!["-c".into(), "sleep 30".into(), rom_a.to_string_lossy().into_owned()],
    ));
    let game_b = crate::catalog::entry(
        "emulated",
        "bbb",
        "Mario",
        vec![Installation {
            library: "emulated:folder".into(),
            path: rom_b.to_string_lossy().into_owned(),
            os: Os::Linux,
            state: "installed".into(),
            last_seen: 0,
        }],
        "emulated:folder",
    );

    let found = running([&game_a, &game_b].into_iter()).unwrap();
    assert_eq!(found[&game_a.key][0].pid, proc_a.0.id());
    assert_eq!(found[&game_b.key][0].pid, proc_b.0.id());

    quit(&game_a, &found[&game_a.key]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while proc_a.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(proc_a.0.try_wait().unwrap().is_some());
    assert!(proc_b.0.try_wait().unwrap().is_none());

    let script = dir.path().join("play.sh");
    fs::write(&script, "sleep 30\ntrue\n").unwrap();
    let mut script_proc = Fixture(Command::new("/bin/sh").arg(&script).spawn().unwrap());
    let mut sideload = crate::catalog::entry(
        "sideload",
        "custom-1",
        "Custom Script",
        vec![Installation {
            library: "sideload".into(),
            path: dir.path().to_string_lossy().into_owned(),
            os: Os::Linux,
            state: "installed".into(),
            last_seen: 0,
        }],
        "sideload",
    );
    sideload.launch = Some(crate::catalog::command(
        "Sideloaded",
        "/bin/sh".into(),
        vec![script.to_string_lossy().into_owned()],
    ));
    let tracked = running(std::iter::once(&sideload)).unwrap();
    assert_eq!(tracked[&sideload.key][0].pid, script_proc.0.id());
    quit(&sideload, &tracked[&sideload.key]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while script_proc.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(script_proc.0.try_wait().unwrap().is_some());
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    fn query<T: serde::de::DeserializeOwned>(input: serde_json::Value) -> Result<T, String> {
        let input = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        let mut command = if Path::new("/.flatpak-info").is_file() {
            let mut command = Command::new("flatpak-spawn");
            command.args(["--host", "python3"]);
            command
        } else {
            Command::new("python3")
        };
        let mut child = command
            .args(["-I", "-c", include_str!("game_sessions/linux.py")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start game process tracking: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&input);
        }
        let response = child.wait_with_output().map_err(|e| e.to_string())?;
        let mut value: serde_json::Value = serde_json::from_slice(&response.stdout)
            .map_err(|_| "Game process tracking could not read the host process list")?;
        if let Some(error) = value["error"].as_str() {
            return Err(error.into());
        }
        serde_json::from_value(value["data"].take())
            .map_err(|_| "Game process tracking returned an invalid response".into())
    }

    pub(super) fn running(
        targets: &[Target<'_>],
    ) -> Result<HashMap<String, Vec<ProcessId>>, String> {
        query(serde_json::json!({"targets": targets}))
    }

    pub(super) fn quit(target: &Target<'_>, processes: &[ProcessId]) -> Result<(), String> {
        query(serde_json::json!({"targets": [target], "quit": processes}))
    }
}

#[cfg(target_os = "windows")]
#[path = "game_sessions/windows.rs"]
mod platform;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod platform {
    use super::*;

    pub(super) fn running(_: &[Target<'_>]) -> Result<HashMap<String, Vec<ProcessId>>, String> {
        Err("Game process tracking is unavailable on this OS".into())
    }

    pub(super) fn quit(_: &Target<'_>, _: &[ProcessId]) -> Result<(), String> {
        Err("Game process tracking is unavailable on this OS".into())
    }
}
