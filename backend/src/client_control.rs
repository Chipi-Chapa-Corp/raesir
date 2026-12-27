use crate::{model::OwnedLibrary, platform, steam_control};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    env,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use sysinfo::{Pid, ProcessStatus, ProcessesToUpdate, Signal, System};

const STEAM_BACKGROUND_FLAGS: [&str; 3] = ["-silent", "-nochatui", "-nofriendsui"];

#[derive(Clone, Debug, Serialize)]
pub struct Client {
    pub root: String,
    pub label: String,
    #[serde(skip)]
    program: PathBuf,
    #[serde(skip)]
    prefix: Vec<String>,
}

impl Client {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(&self.prefix)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW only suppresses a console. Also request
            // SW_HIDE for Steam's initial window, in addition to -silent.
            command.creation_flags(0x08000000).show_window(0);
        }
        command
    }
}

pub fn clients() -> Vec<Client> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for source in platform::local_sources() {
        let Ok(root) = Path::new(&source.path).canonicalize() else {
            continue;
        };
        if !seen.insert(root.clone()) {
            continue;
        }
        let flatpak = source.path.contains("com.valvesoftware.Steam");
        let (program, prefix) = if flatpak {
            let Some(program) = find_program("flatpak") else {
                continue;
            };
            (
                program,
                vec!["run".into(), "com.valvesoftware.Steam".into()],
            )
        } else if cfg!(windows) {
            (root.join("steam.exe"), Vec::new())
        } else if let Some(program) = find_program("steam") {
            (program, Vec::new())
        } else {
            (root.join("steam.sh"), Vec::new())
        };
        if !program.is_file() {
            continue;
        }
        result.push(Client {
            label: format!(
                "{} Steam — {}",
                if flatpak { "Flatpak" } else { "Native" },
                root.display()
            ),
            root: root.to_string_lossy().into(),
            program,
            prefix,
        });
    }
    let running = snapshot();
    result.sort_by_key(|c| {
        (
            !running.processes().values().any(|p| belongs_to(p, &c.root)),
            !c.label.starts_with("Flatpak"),
        )
    });
    result
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn ensure_steam_ready(
    root: &Path,
    appid: u32,
    installation: &Path,
) -> Result<(), String> {
    if env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some() {
        return Ok(());
    }
    let (Ok(root), Ok(installation)) = (root.canonicalize(), installation.canonicalize()) else {
        return Ok(());
    };
    let Some((program, mut argv)) = steam_launcher(&root) else {
        return Ok(());
    };
    argv.extend(STEAM_BACKGROUND_FLAGS.map(str::to_owned));
    let target = crate::catalog::command("Steam", program.to_string_lossy().into_owned(), argv);
    let _ = run_steam_ipc(&root, &target.target, |wait_for_logon| {
        crate::mods::steam::ensure_ready(&root, appid, Some(&installation), wait_for_logon)
    })?;
    Ok(())
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn run_steam_ipc(
    root: &Path,
    start_target: &crate::model::ActionTarget,
    action: impl FnMut(bool) -> Result<(), crate::mods::steam::Error>,
) -> Result<bool, String> {
    // Serialize startup requests so a second Play can reuse the same client.
    static LAUNCH: Mutex<()> = Mutex::new(());
    let _launch = LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
    launch_through_ipc(
        action,
        || {
            if client_running(root) {
                return Ok(());
            }
            crate::actions::dispatch_background(start_target)
        },
        Duration::from_secs(45),
        Duration::from_secs(5),
        Duration::from_millis(250),
    )
}

fn client_running(root: &Path) -> bool {
    let root_text = root
        .canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned();
    if snapshot()
        .processes()
        .values()
        .any(|process| belongs_to(process, &root_text))
    {
        return true;
    }
    #[cfg(target_os = "linux")]
    if root_text.contains("com.valvesoftware.Steam")
        && let Some(flatpak) = find_program("flatpak")
        && let Ok(output) = Command::new(flatpak)
            .args(["ps", "--columns=application"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        && output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line.trim() == "com.valvesoftware.Steam")
    {
        return true;
    }
    false
}

pub fn start_background(root: &Path) -> Result<(), String> {
    if env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some() {
        return Err("Steam IPC is disabled for isolated diagnostics".into());
    }
    static LAST_START: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST_START.lock().unwrap_or_else(|e| e.into_inner());
    if client_running(root) {
        return Ok(());
    }
    if last.is_some_and(|started| started.elapsed() < Duration::from_secs(45)) {
        return Ok(());
    }
    let (program, mut argv) =
        steam_launcher(root).ok_or("Could not find a local Steam client to start")?;
    argv.extend(STEAM_BACKGROUND_FLAGS.map(str::to_owned));
    let target = crate::catalog::command("Steam", program.to_string_lossy().into_owned(), argv);
    crate::actions::dispatch_background(&target.target)?;
    *last = Some(Instant::now());
    Ok(())
}

pub(crate) fn launch_app(
    root: &Path,
    appid: u32,
    installation: &Path,
    args: &[String],
) -> Result<(), String> {
    let (program, mut argv) =
        steam_launcher(root).ok_or("Could not start this game's Steam client in the background")?;
    argv.extend(STEAM_BACKGROUND_FLAGS.map(str::to_owned));
    let send = |argv| {
        let target = crate::catalog::command("Steam", program.to_string_lossy().into_owned(), argv);
        crate::actions::dispatch_background(&target.target)
    };
    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    if env::var_os("RAESIR_DISABLE_STEAM_IPC").is_none()
        && let (Ok(root), Ok(installation)) = (root.canonicalize(), installation.canonicalize())
    {
        let start_target = crate::catalog::command(
            "Steam",
            program.to_string_lossy().into_owned(),
            argv.clone(),
        );
        let launched = run_steam_ipc(&root, &start_target.target, |wait_for_logon| {
            crate::mods::steam::launch_app(&root, appid, args, Some(&installation), wait_for_logon)
        })?;
        if launched {
            return Ok(());
        }
    }
    #[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
    let _ = installation;
    argv.extend(["-applaunch".into(), appid.to_string()]);
    argv.extend_from_slice(args);
    send(argv)
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn launch_through_ipc(
    mut launch: impl FnMut(bool) -> Result<(), crate::mods::steam::Error>,
    start_if_needed: impl FnOnce() -> Result<(), String>,
    startup_wait: Duration,
    app_grace: Duration,
    interval: Duration,
) -> Result<bool, String> {
    use crate::mods::steam::Error;
    let mut result = launch(false);
    if matches!(result, Err(Error::NotRunning | Error::NotReady)) {
        if matches!(result, Err(Error::NotRunning)) {
            start_if_needed()?;
        }
        let deadline = Instant::now() + startup_wait;
        let mut app_deadline: Option<Instant> = None;
        loop {
            match result {
                Err(Error::NotRunning | Error::NotReady) if Instant::now() < deadline => {
                    thread::sleep(interval);
                    result = launch(true);
                }
                Err(Error::AppNotReady) => {
                    let limit = *app_deadline
                        .get_or_insert_with(|| (Instant::now() + app_grace).min(deadline));
                    if Instant::now() < limit {
                        thread::sleep(interval);
                        result = launch(true);
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        if matches!(result, Err(Error::NotReady | Error::AppNotReady)) {
            result = launch(false);
        }
    }
    match result {
        Ok(()) => Ok(true),
        Err(Error::NotRunning | Error::NotReady | Error::AppNotReady | Error::Unavailable(_)) => {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn shortcut_launch_action(
    root: &Path,
    game_id: u64,
) -> Option<crate::model::GameAction> {
    let (program, mut argv) = steam_launcher(root)?;
    argv.extend(STEAM_BACKGROUND_FLAGS.map(str::to_owned));
    argv.push(format!("steam://rungameid/{game_id}"));
    Some(crate::catalog::command(
        "Steam",
        program.to_string_lossy().into_owned(),
        argv,
    ))
}

fn steam_launcher(root: &Path) -> Option<(PathBuf, Vec<String>)> {
    let root = root.canonicalize().ok()?;
    match clients()
        .into_iter()
        .find(|client| Path::new(&client.root) == root)
    {
        Some(client) => Some((client.program, client.prefix)),
        None => {
            let program = root.join(if cfg!(windows) { "steam.exe" } else { "steam.sh" });
            program.is_file().then_some((program, Vec::new()))
        }
    }
}

fn find_program(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| p.is_file())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Identity {
    pid: Pid,
    started: u64,
}

fn snapshot() -> System {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::nothing()
            .with_exe(sysinfo::UpdateKind::OnlyIfNotSet)
            .with_cmd(sysinfo::UpdateKind::OnlyIfNotSet)
            .without_tasks(),
    );
    system
}

fn is_steam(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.eq_ignore_ascii_case("steam") || name.eq_ignore_ascii_case("steam.exe")
}

fn belongs_to(process: &sysinfo::Process, root: &str) -> bool {
    let matches_root = |exe: &Path| {
        #[cfg(windows)]
        return exe
            .parent()
            .is_some_and(|parent| crate::epic::key(parent) == root.to_lowercase());
        #[cfg(not(windows))]
        exe.starts_with(root)
    };
    is_steam(process.name())
        && (process.exe().is_some_and(matches_root)
            || process
                .cmd()
                .first()
                .is_some_and(|arg| matches_root(Path::new(arg))))
}

struct Lease {
    client: Client,
    child: Child,
    owned: BTreeSet<Identity>,
    before: BTreeSet<Identity>,
    keep_running: bool,
}

impl Lease {
    fn capture(&mut self, system: &System) {
        let root = Pid::from_u32(self.child.id());
        if let Some(p) = system
            .process(root)
            .filter(|_| self.child.try_wait().ok().flatten().is_none())
        {
            self.owned.insert(Identity {
                pid: root,
                started: p.start_time(),
            });
        }
        let group_is_owned = self.alive(system);
        loop {
            let old_len = self.owned.len();
            for (pid, process) in system.processes() {
                // Record helpers, not arbitrary games that a user might start.
                let helper = process
                    .name()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains("steam");
                if helper
                    && (process.parent().is_some_and(|parent| {
                        self.owned.iter().any(|p| {
                            p.pid == parent
                                && system
                                    .process(parent)
                                    .is_some_and(|current| current.start_time() == p.started)
                        })
                    }) || (group_is_owned && in_process_group(*pid, root)))
                {
                    let identity = Identity {
                        pid: *pid,
                        started: process.start_time(),
                    };
                    if !self.before.contains(&identity) {
                        self.owned.insert(identity);
                    }
                }
            }
            if self.owned.len() == old_len {
                break;
            }
        }
    }
    fn alive(&self, system: &System) -> bool {
        self.owned.iter().any(|id| {
            system.process(id.pid).is_some_and(|p| {
                p.start_time() == id.started && p.status() != ProcessStatus::Zombie
            })
        })
    }
    fn signal(&self, system: &System, signal: Signal) {
        for id in &self.owned {
            if let Some(p) = system
                .process(id.pid)
                .filter(|p| p.start_time() == id.started)
            {
                let _ = p.kill_with(signal);
            }
        }
    }
    fn stop(&mut self) -> Result<(), String> {
        // A user-requested install/removal belongs to Steam and continues after Raesir
        // closes. Only temporary library-lookup sessions are shut down here.
        if self.keep_running {
            let _ = self.child.try_wait();
            return Ok(());
        }
        let mut system = snapshot();
        self.capture(&system);
        if self.alive(&system) {
            // -shutdown is a global client command: send it only while our own
            // recorded Steam PID still exists. Never send it to a replacement.
            let has_our_steam = self.owned.iter().any(|id| {
                system
                    .process(id.pid)
                    .is_some_and(|p| p.start_time() == id.started && is_steam(p.name()))
            });
            if has_our_steam && let Ok(mut shutdown) = self.client.command(&["-shutdown"]).spawn() {
                let until = Instant::now() + Duration::from_secs(3);
                while Instant::now() < until {
                    if shutdown.try_wait().ok().flatten().is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                if shutdown.try_wait().ok().flatten().is_none() {
                    let _ = shutdown.kill();
                }
                let _ = shutdown.wait();
            }
            let until = Instant::now() + Duration::from_secs(4);
            while Instant::now() < until {
                system = snapshot();
                self.capture(&system);
                if !self.alive(&system) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            self.signal(&system, Signal::Term);
            thread::sleep(Duration::from_millis(150));
            system = snapshot();
            self.signal(&system, Signal::Kill);
        }
        // This is our exact bootstrap Child handle, not an arbitrary Steam PID.
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        let until = Instant::now() + Duration::from_secs(2);
        while self.alive(&snapshot()) {
            if Instant::now() > until {
                return Err(
                    "Steam has not exited. Close Steam, then retry closing Raesir.".into(),
                );
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn in_process_group(pid: Pid, group: Pid) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_ascii_whitespace().nth(2))
        .and_then(|id| id.parse::<u32>().ok())
        == Some(group.as_u32())
}
#[cfg(not(target_os = "linux"))]
fn in_process_group(_pid: Pid, _group: Pid) -> bool {
    false
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeState {
    Running,
    PreStart,
    Started,
}

fn wait_for_control_ready(
    mut probe: impl FnMut() -> Result<steam_control::Status, steam_control::Error>,
    closing: impl Fn() -> bool,
    startup_timeout: Duration,
    license_grace: Duration,
    interval: Duration,
) -> Result<(), steam_control::Error> {
    use steam_control::Error;
    let deadline = Instant::now() + startup_timeout;
    let mut license_deadline: Option<Instant> = None;
    loop {
        match probe() {
            Ok(_) => return Ok(()),
            Err(Error::SignedOut | Error::Network) if Instant::now() < deadline && !closing() => {
                thread::sleep(interval);
            }
            Err(Error::NotOwned) if !closing() => {
                // Steam can report BLoggedOn() slightly before ClientLicenseList
                // finishes populating app subscriptions after a fresh start.
                let limit = *license_deadline
                    .get_or_insert_with(|| (Instant::now() + license_grace).min(deadline));
                if Instant::now() < limit {
                    thread::sleep(interval);
                } else {
                    return Err(Error::NotOwned);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

#[derive(Default)]
pub struct Manager {
    lease: Mutex<Option<Lease>>,
    pub closing: AtomicBool,
    pub cleaned: AtomicBool,
}

#[derive(Serialize)]
pub struct Status {
    pub clients: Vec<Client>,
    pub managed_root: Option<String>,
    pub external_running: bool,
    pub supported: bool,
}

impl Manager {
    pub fn running(&self) -> bool {
        snapshot().processes().values().any(|p| is_steam(p.name()))
    }

    pub fn status(&self) -> Status {
        let managed_root = self
            .lease
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|l| l.client.root.clone());
        Status {
            clients: clients(),
            external_running: managed_root.is_none() && self.running(),
            managed_root,
            supported: crate::steam_ipc::supported(),
        }
    }
    pub fn read_library(&self, root: &str) -> Result<OwnedLibrary, String> {
        if env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some() {
            return Err("Steam IPC is disabled for isolated diagnostics".into());
        }
        if !crate::steam_ipc::supported() {
            return Err("Client-auth lookup requires 64-bit Windows or Linux.".into());
        }
        let client = clients()
            .into_iter()
            .find(|c| c.root == root)
            .ok_or("Choose a locally detected Steam client first.")?;
        self.read_client(client, false, false, |root, _| self.probe(root))
    }
    fn read_client<T>(
        &self,
        client: Client,
        allow_start: bool,
        keep_running: bool,
        mut probe: impl FnMut(&str, bool) -> Result<T, String>,
    ) -> Result<T, String> {
        self.read_client_with_state(client, allow_start, keep_running, |root, state| {
            probe(root, state == ProbeState::Started)
        })
    }
    fn read_client_with_state<T>(
        &self,
        client: Client,
        allow_start: bool,
        keep_running: bool,
        mut probe: impl FnMut(&str, ProbeState) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut lock = self
            .lease
            .lock()
            .map_err(|_| "Steam manager is unavailable")?;
        if self.closing.load(Ordering::SeqCst) {
            return Err("Raesir is shutting down".into());
        }
        let mut started = false;
        if let Some(lease) = lock.as_ref() {
            if lease.client.root != client.root {
                return Err(
                    "Stop the managed Steam client before selecting another installation.".into(),
                );
            }
        } else {
            let before = snapshot();
            if before
                .processes()
                .values()
                .any(|p| belongs_to(p, &client.root))
            {
                // Borrow the running session without creating a lease. Neither
                // Stop nor app exit may send shutdown or signals to this client,
                // even when the lookup fails or the external client exits.
                return probe(&client.root, ProbeState::Running);
            }
            // A sandbox's PID namespace can hide an already-running Steam.
            // A successful IPC lookup is stronger evidence than an empty process
            // snapshot. Borrow that session without starting or owning a client.
            let initial_state = if allow_start {
                ProbeState::PreStart
            } else {
                ProbeState::Running
            };
            match probe(&client.root, initial_state) {
                Ok(value) => return Ok(value),
                Err(error) if !allow_start => return Err(error),
                Err(_) => {}
            }
            let before = before
                .processes()
                .iter()
                .map(|(pid, p)| Identity {
                    pid: *pid,
                    started: p.start_time(),
                })
                .collect();
            let child = client
                .command(&STEAM_BACKGROUND_FLAGS)
                .spawn()
                .map_err(|e| format!("Could not start Steam: {e}"))?;
            started = true;
            *lock = Some(Lease {
                client,
                child,
                owned: BTreeSet::new(),
                before,
                keep_running: false,
            });
            // Track the bootstrap while it starts; no retries that spawn clients.
            for _ in 0..15 {
                lock.as_mut().unwrap().capture(&snapshot());
                if self.closing.load(Ordering::SeqCst) {
                    return Err("Raesir is shutting down".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        let lease = lock.as_mut().unwrap();
        lease.capture(&snapshot());
        if !lease.alive(&snapshot()) {
            return Err("Steam exited during startup. Check the client/runtime, stop the managed session and retry.".into());
        }
        // Protect the client before sending a mutation: shutdown may race the
        // reply, and an accepted Steam operation must survive that race.
        lease.keep_running |= keep_running;
        let state = if started {
            ProbeState::Started
        } else {
            ProbeState::Running
        };
        let result = probe(&lease.client.root, state);
        lease.capture(&snapshot());
        result
    }
    fn probe(&self, root: &str) -> Result<OwnedLibrary, String> {
        let output = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
        let mut command = Self::helper_command().map_err(|e| e.to_string())?;
        let mut child = command
            .args(["--steam-library-probe", root])
            .arg(output.path())
            .spawn()
            .map_err(|_| "Could not start the isolated Steam IPC helper")?;
        let until = Instant::now() + Duration::from_secs(15);
        let status = loop {
            if self.closing.load(Ordering::SeqCst) || Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Steam lookup cancelled or timed out. Finish signing in to Steam, then retry. The previous library was kept.".into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(50)),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Cannot monitor the Steam IPC helper".into());
                }
            }
        };
        if !status.success() {
            return Err("The Steam IPC helper failed. This client build/runtime may be incompatible; the previous library was kept.".into());
        }
        let json = crate::steam::read_text(output.path())?;
        serde_json::from_str::<Result<OwnedLibrary, String>>(&json)
            .map_err(|_| "Steam IPC returned no valid result".to_string())?
    }
    pub fn stop(&self) -> Result<(), String> {
        // Dropping the lease always runs cleanup, including failed login/import.
        let mut lease = self.lease.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(client) = lease.as_mut() {
            client.stop()?;
        }
        lease.take();
        Ok(())
    }

    pub fn control(
        &self,
        root: &str,
        appid: u32,
        operation: &str,
        allow_start: bool,
    ) -> Result<steam_control::Status, steam_control::Error> {
        use steam_control::Error;
        if env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some() {
            return Err(Error::Unavailable);
        }
        let client = clients()
            .into_iter()
            .find(|c| c.root == root)
            .ok_or(Error::Unavailable)?;
        let mutates_client = matches!(
            operation,
            "install" | "uninstall" | "pause" | "resume" | "claim" | "claim_install"
        );
        let keep_running = matches!(
            operation,
            "install" | "uninstall" | "pause" | "resume" | "claim_install"
        );
        let needs_license = matches!(operation, "install" | "resume");
        let needs_online = matches!(operation, "claim" | "claim_install");
        self.read_client_with_state(
            client,
            allow_start && mutates_client,
            keep_running,
            |root, state| {
                if state == ProbeState::Started {
                    // Retry the read-only readiness check while Steam signs in
                    // and loads licenses. Submit the actual mutation once.
                    let probe_op = if needs_online { "probe_online" } else { "probe" };
                    let probe_appid = if needs_license { appid } else { 0 };
                    if let Err(error) = wait_for_control_ready(
                        || self.control_helper(root, probe_appid, probe_op),
                        || self.closing.load(Ordering::SeqCst),
                        Duration::from_secs(45),
                        Duration::from_secs(5),
                        Duration::from_millis(250),
                    ) {
                        return Ok(Err(error));
                    }
                }
                match self.control_helper(root, appid, operation) {
                    Err(Error::Unavailable | Error::SignedOut)
                        if state == ProbeState::PreStart =>
                    {
                        Err("Steam's control interface is not ready".into())
                    }
                    result => Ok(result),
                }
            },
        )
        .map_err(|_| Error::Unavailable)?
    }

    pub fn shader_settings(
        &self,
        root: &str,
        allow_start: bool,
    ) -> Result<crate::steam_shader::ShaderSettings, crate::steam_shader::Error> {
        self.run_shader(root, allow_start, false, |root| {
            crate::steam_shader::status(Path::new(root))
        })
    }

    pub fn set_shader_enabled(
        &self,
        root: &str,
        enabled: bool,
    ) -> Result<crate::steam_shader::ShaderSettings, crate::steam_shader::Error> {
        self.run_shader(root, true, true, |root| {
            crate::steam_shader::set_enabled(Path::new(root), enabled)
        })
    }

    pub fn set_shader_background_processing(
        &self,
        root: &str,
        enabled: bool,
    ) -> Result<crate::steam_shader::ShaderSettings, crate::steam_shader::Error> {
        self.run_shader(root, true, true, |root| {
            crate::steam_shader::set_background_processing(Path::new(root), enabled)
        })
    }

    fn run_shader<T>(
        &self,
        root: &str,
        allow_start: bool,
        keep_running: bool,
        mut op: impl FnMut(&str) -> Result<T, crate::steam_shader::Error>,
    ) -> Result<T, crate::steam_shader::Error> {
        use crate::steam_shader::Error;
        if env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some() {
            return Err(Error::Unavailable(
                "Steam IPC is disabled for isolated diagnostics".into(),
            ));
        }
        let client = clients()
            .into_iter()
            .find(|c| c.root == root)
            .ok_or_else(|| Error::Unavailable("No local Steam client found".into()))?;
        self.read_client_with_state(client, allow_start, keep_running, |root, state| {
            if state == ProbeState::Started {
                let deadline = Instant::now() + Duration::from_secs(45);
                while Instant::now() < deadline && !self.closing.load(Ordering::SeqCst) {
                    match crate::steam_shader::status(Path::new(root)) {
                        Ok(_) => break,
                        Err(Error::NotRunning | Error::NotReady) => {
                            thread::sleep(Duration::from_millis(250));
                        }
                        Err(error) => return Ok(Err(error)),
                    }
                }
            }
            match op(root) {
                Err(Error::NotRunning | Error::NotReady) if state == ProbeState::PreStart => {
                    Err("Steam's shader interface is not ready".into())
                }
                result => Ok(result),
            }
        })
        .map_err(Error::Unavailable)?
    }

    fn control_helper(
        &self,
        root: &str,
        appid: u32,
        operation: &str,
    ) -> Result<steam_control::Status, steam_control::Error> {
        use steam_control::Error;
        let output = tempfile::NamedTempFile::new().map_err(|_| Error::Unavailable)?;
        let mut command = Self::helper_command().map_err(|_| Error::Unavailable)?;
        let mut child = command
            .args(["--steam-control", root, operation, &appid.to_string()])
            .arg(output.path())
            .spawn()
            .map_err(|_| Error::Unavailable)?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(Error::Unavailable),
                Ok(None) if !self.closing.load(Ordering::SeqCst) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(30))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Unavailable);
                }
            }
        }
        let bytes = std::fs::read(output.path()).map_err(|_| Error::Unavailable)?;
        serde_json::from_slice::<Result<steam_control::Status, Error>>(&bytes)
            .map_err(|_| Error::Unavailable)?
    }

    fn helper_command() -> std::io::Result<Command> {
        let mut command = Command::new(env::current_exe()?);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        Ok(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_startup_waits_for_logon_and_license_sync() {
        use steam_control::{Error, Status};

        let ok = || {
            Ok(Status {
                state: 0,
                library: 0,
                download_total: None,
                downloaded: None,
            })
        };
        let mut sequence = [
            Err(Error::SignedOut),
            Err(Error::Network),
            Err(Error::Network),
            Err(Error::NotOwned),
            ok(),
        ]
        .into_iter();
        let mut calls = 0;
        assert_eq!(
            wait_for_control_ready(
                || {
                    calls += 1;
                    sequence.next().expect("unexpected extra probe")
                },
                || false,
                Duration::from_secs(2),
                Duration::from_secs(1),
                Duration::from_millis(1),
            ),
            Ok(())
        );
        assert_eq!(calls, 5);

        // Unowned apps fail once the short post-logon license grace elapses,
        // without waiting for the full startup timeout.
        let started = Instant::now();
        assert_eq!(
            wait_for_control_ready(
                || Err(Error::NotOwned),
                || false,
                Duration::from_secs(5),
                Duration::from_millis(15),
                Duration::from_millis(1),
            ),
            Err(Error::NotOwned)
        );
        assert!(started.elapsed() < Duration::from_secs(1));

        // Incompatible IPC fails immediately without retrying.
        let mut unavailable_calls = 0;
        assert_eq!(
            wait_for_control_ready(
                || {
                    unavailable_calls += 1;
                    Err(Error::Unavailable)
                },
                || false,
                Duration::from_secs(5),
                Duration::from_secs(1),
                Duration::from_millis(1),
            ),
            Err(Error::Unavailable)
        );
        assert_eq!(unavailable_calls, 1);
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    #[test]
    fn game_launch_retries_startup_without_resubmitting_a_launch() {
        use crate::mods::steam::Error;
        let fast = Duration::from_millis(1);

        assert_eq!(
            launch_through_ipc(
                |wait| {
                    assert!(!wait);
                    Ok(())
                },
                || panic!("Steam is already ready"),
                Duration::ZERO,
                Duration::ZERO,
                fast,
            ),
            Ok(true)
        );

        let mut sequence = [
            Err(Error::NotRunning),
            Err(Error::NotRunning),
            Err(Error::NotReady),
            Err(Error::AppNotReady),
            Ok(()),
        ]
        .into_iter();
        let mut wait_flags = Vec::new();
        let mut starts = 0;
        assert_eq!(
            launch_through_ipc(
                |wait| {
                    wait_flags.push(wait);
                    sequence.next().expect("launch attempted again")
                },
                || {
                    starts += 1;
                    Ok(())
                },
                Duration::from_secs(2),
                Duration::from_secs(1),
                fast,
            ),
            Ok(true)
        );
        assert_eq!(starts, 1);
        assert_eq!(wait_flags, vec![false, true, true, true, true]);
        assert!(sequence.next().is_none());

        let mut mid_start = [Err(Error::NotReady), Err(Error::AppNotReady), Ok(())].into_iter();
        assert_eq!(
            launch_through_ipc(
                |_| mid_start.next().expect("mid-startup retry"),
                || panic!("Steam is already starting"),
                Duration::from_secs(2),
                Duration::from_secs(1),
                fast,
            ),
            Ok(true)
        );

        let mut offline_cold = [Err(Error::NotRunning), Err(Error::NotReady), Ok(())].into_iter();
        let mut offline_waits = Vec::new();
        assert_eq!(
            launch_through_ipc(
                |wait| {
                    offline_waits.push(wait);
                    offline_cold.next().unwrap_or(Err(Error::NotReady))
                },
                || Ok(()),
                Duration::from_millis(5),
                Duration::from_millis(5),
                Duration::from_millis(10),
            ),
            Ok(true)
        );
        assert_eq!(offline_waits, vec![false, true, false]);

        let started = Instant::now();
        assert_eq!(
            launch_through_ipc(
                |wait| {
                    if wait {
                        Err(Error::AppNotReady)
                    } else {
                        Err(Error::NotRunning)
                    }
                },
                || Ok(()),
                Duration::from_secs(5),
                Duration::from_millis(15),
                fast,
            ),
            Ok(false)
        );
        assert!(started.elapsed() < Duration::from_secs(1));

        assert_eq!(
            launch_through_ipc(
                |_| Err(Error::AppNotReady),
                || panic!("already-running mismatched session should not start Steam"),
                Duration::from_secs(5),
                Duration::from_secs(5),
                fast,
            ),
            Ok(false)
        );
        assert_eq!(
            launch_through_ipc(
                |_| Err(Error::NotRunning),
                || Ok(()),
                Duration::ZERO,
                Duration::ZERO,
                fast,
            ),
            Ok(false)
        );
        assert_eq!(
            launch_through_ipc(
                |_| Err(Error::Unavailable("incompatible client".into())),
                || panic!("an incompatible IPC interface cannot become ready"),
                Duration::ZERO,
                Duration::ZERO,
                fast,
            ),
            Ok(false)
        );
        assert_eq!(
            launch_through_ipc(
                |_| Err(Error::Failed("Steam's reply was lost".into())),
                || panic!("Steam may already have launched the game"),
                Duration::ZERO,
                Duration::ZERO,
                fast,
            ),
            Err("Steam's reply was lost".into())
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn existing_client_is_borrowed_and_survives_success_failure_and_cleanup() {
        struct Fixture(Child);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("steam");
        let mut external = Fixture(crate::test_process::spawn(&executable));
        let process = Pid::from_u32(external.0.id());
        assert!(is_steam(snapshot().process(process).unwrap().name()));
        let manager = Manager::default();
        let client = Client {
            root: dir.path().to_string_lossy().into(),
            label: "external fixture".into(),
            // Any attempt to start or shut down this client fails the test.
            program: dir.path().join("must-not-be-launched"),
            prefix: vec![],
        };
        for fail in [false, true] {
            let mut probed = false;
            let result = manager.read_client(client.clone(), false, false, |root, started| {
                probed = true;
                assert!(!started);
                assert_eq!(root, client.root);
                if fail {
                    Err("fixture lookup failed".into())
                } else {
                    Ok(OwnedLibrary {
                        steamid: "fixture account".into(),
                        games: vec![],
                        source: "steam_client".into(),
                    })
                }
            });
            assert!(probed);
            assert_eq!(result.is_err(), fail);
            assert!(manager.lease.lock().unwrap().is_none());
            assert!(manager.status().external_running);
            manager.stop().unwrap();
            assert!(external.0.try_wait().unwrap().is_none());
        }
        drop(manager);
        assert!(external.0.try_wait().unwrap().is_none());
    }
    #[test]
    fn running_client_hidden_by_pid_namespace_is_borrowed_without_a_lease() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::default();
        let client = Client {
            root: dir.path().to_string_lossy().into(),
            label: "Steam outside this PID namespace".into(),
            // A launch attempt is a failure, even though no process is visible.
            program: dir.path().join("must-not-be-launched"),
            prefix: vec![],
        };
        let mut lookups = 0;
        let owned = manager
            .read_client(client.clone(), false, false, |root, started| {
                lookups += 1;
                assert!(!started);
                assert_eq!(root, client.root);
                Ok(OwnedLibrary {
                    steamid: "fixture account".into(),
                    games: vec![crate::model::OwnedGame {
                        appid: 42,
                        name: "Purchased game".into(),
                        is_demo: false,
                    }],
                    source: "steam_client".into(),
                })
            })
            .unwrap();
        assert_eq!(lookups, 1);
        assert_eq!(owned.games[0].appid, 42);
        assert!(manager.lease.lock().unwrap().is_none());
        manager.stop().unwrap();
        assert!(manager.lease.lock().unwrap().is_none());
    }

    #[test]
    fn pid_reuse_is_not_a_matching_process_identity() {
        assert_ne!(
            Identity {
                pid: Pid::from_u32(42),
                started: 1
            },
            Identity {
                pid: Pid::from_u32(42),
                started: 2
            }
        );
        assert!(is_steam(std::ffi::OsStr::new("steam.exe")));
        assert!(!is_steam(std::ffi::OsStr::new("steamwebhelper")));
    }
    #[cfg(unix)]
    #[test]
    fn cleanup_only_terminates_the_owned_child() {
        let mut unrelated = Command::new("sleep").arg("20").spawn().unwrap();
        let child = Command::new("sleep").arg("20").spawn().unwrap();
        let id = Pid::from_u32(child.id());
        let client = Client {
            root: "/nonexistent-test-steam".into(),
            label: "fixture".into(),
            program: "/bin/false".into(),
            prefix: vec![],
        };
        let mut lease = Lease {
            client,
            child,
            owned: BTreeSet::new(),
            before: BTreeSet::new(),
            keep_running: false,
        };
        lease.capture(&snapshot());
        assert!(lease.owned.iter().any(|i| i.pid == id));
        lease.keep_running = true;
        lease.stop().unwrap();
        assert!(lease.child.try_wait().unwrap().is_none());
        lease.keep_running = false;
        lease.stop().unwrap();
        assert!(lease.child.try_wait().unwrap().is_some());
        assert!(unrelated.try_wait().unwrap().is_none());
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
    }
}
