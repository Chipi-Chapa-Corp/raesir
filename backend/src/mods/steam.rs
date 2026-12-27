//! A disposable IPC helper for Steam-owned launches and temporary launch options.
//! Signatures: OpenSteamClient/OpenSteamworks Generated/IClientConfigStore.cs and
//! IClientAppManager.cs. The proxy markers below were checked against Linux and
//! Windows x64 Steam clients before enabling mutations; an unknown ABI fails closed.
use super::*;
use std::process::{Command, Stdio};

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Read {
        appid: u32,
    },
    Set {
        appid: u32,
        expected: Option<String>,
        value: Option<String>,
    },
    Ready {
        appid: u32,
        #[serde(default)]
        installed_at: Option<PathBuf>,
        #[serde(default)]
        wait_for_logon: bool,
    },
    Launch {
        appid: u32,
        args: String,
        #[serde(default)]
        installed_at: Option<PathBuf>,
        #[serde(default)]
        wait_for_logon: bool,
    },
    WorkshopSubscribe {
        appid: u32,
        item: u64,
    },
    WorkshopUnsubscribe {
        appid: u32,
        item: u64,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Error {
    NotRunning,
    NotReady,
    AppNotReady,
    Unavailable(String),
    Failed(String),
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        match error {
            Error::NotRunning | Error::NotReady | Error::AppNotReady => {
                "Finish signing in to Steam, then retry the launch".into()
            }
            Error::Unavailable(message) | Error::Failed(message) => message,
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) fn ensure_ready(
    root: &Path,
    appid: u32,
    installed_at: Option<&Path>,
    wait_for_logon: bool,
) -> Result<(), Error> {
    call(
        root,
        Request::Ready {
            appid,
            installed_at: installed_at.map(Path::to_path_buf),
            wait_for_logon,
        },
    )
    .map(|_| ())
}

#[cfg(any(windows, test))]
fn join_windows_args(args: &[String]) -> Result<String, Error> {
    let mut joined = String::new();
    for (index, arg) in args.iter().enumerate() {
        if arg.contains('\0') {
            return Err(Error::Failed("Invalid game launch arguments".into()));
        }
        if index > 0 {
            joined.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            joined.push_str(arg);
            continue;
        }
        joined.push('"');
        let mut backslashes = 0usize;
        for ch in arg.chars() {
            match ch {
                '\\' => backslashes += 1,
                '"' => {
                    for _ in 0..backslashes * 2 + 1 {
                        joined.push('\\');
                    }
                    joined.push('"');
                    backslashes = 0;
                }
                _ => {
                    for _ in 0..backslashes {
                        joined.push('\\');
                    }
                    joined.push(ch);
                    backslashes = 0;
                }
            }
        }
        for _ in 0..backslashes * 2 {
            joined.push('\\');
        }
        joined.push('"');
    }
    Ok(joined)
}

fn join_launch_args(args: &[String]) -> Result<String, Error> {
    #[cfg(windows)]
    return join_windows_args(args);
    #[cfg(not(windows))]
    shlex::try_join(args.iter().map(String::as_str)).map_err(|e| Error::Failed(e.to_string()))
}

pub(crate) fn launch_app(
    root: &Path,
    appid: u32,
    args: &[String],
    installed_at: Option<&Path>,
    wait_for_logon: bool,
) -> Result<(), Error> {
    let args = join_launch_args(args)?;
    call(
        root,
        Request::Launch {
            appid,
            args,
            installed_at: installed_at.map(Path::to_path_buf),
            wait_for_logon,
        },
    )
    .map(|_| ())
}

pub(crate) fn workshop_subscribe(
    root: &Path,
    appid: u32,
    item: u64,
    subscribe: bool,
) -> Result<(), Error> {
    let request = if subscribe {
        Request::WorkshopSubscribe { appid, item }
    } else {
        Request::WorkshopUnsubscribe { appid, item }
    };
    call(root, request).map(|_| ())
}

pub(crate) fn set_launch_options(
    root: &Path,
    appid: u32,
    value: Option<String>,
) -> Result<(), String> {
    let expected = call(root, Request::Read { appid }).map_err(String::from)?;
    let normalized = value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if expected == normalized {
        return Ok(());
    }
    call(
        root,
        Request::Set {
            appid,
            expected,
            value: normalized,
        },
    )
    .map(|_| ())
    .map_err(String::from)
}

pub(super) fn call(root: &Path, request: Request) -> Result<Option<String>, Error> {
    let unavailable = |e: std::io::Error| Error::Unavailable(e.to_string());
    let input = tempfile::NamedTempFile::new().map_err(unavailable)?;
    crate::storage::write_json(input.path(), &request).map_err(Error::Unavailable)?;
    let output = tempfile::NamedTempFile::new().map_err(unavailable)?;
    let mut command = Command::new(std::env::current_exe().map_err(unavailable)?);
    command
        .arg("--steam-mods")
        .arg(root)
        .arg(input.path())
        .arg(output.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    if let Request::WorkshopSubscribe { appid, .. } | Request::WorkshopUnsubscribe { appid, .. } =
        &request
    {
        command
            .env("SteamAppId", appid.to_string())
            .env("SteamGameId", appid.to_string());
    }
    let mut child = command
        .spawn()
        .map_err(|e| Error::Unavailable(format!("Could not start the Steam launch helper: {e}")))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let failure = |message: &str| {
        if matches!(request, Request::Ready { .. } | Request::Launch { .. })
            && fs::read(output.path()).is_ok_and(|bytes| bytes.is_empty())
        {
            Error::Unavailable(message.into())
        } else {
            Error::Failed(message.into())
        }
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(failure("Steam's launch helper exited unexpectedly")),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure("Steam's launch helper stopped responding"));
            }
        }
    }
    let bytes = fs::read(output.path()).map_err(|e| Error::Failed(e.to_string()))?;
    serde_json::from_slice::<Result<Option<String>, Error>>(&bytes)
        .map_err(|_| failure("Steam's launch helper returned no result"))?
}

/// Executable entrypoint, handled before creating any UI or backend state.
pub fn helper(root: &Path, input: &Path, output: &Path) {
    let result = (|| {
        let bytes = fs::read(input).map_err(|e| Error::Unavailable(e.to_string()))?;
        let request: Request =
            serde_json::from_slice(&bytes).map_err(|e| Error::Unavailable(e.to_string()))?;
        if !matches!(&request, Request::Read { .. } | Request::Ready { .. })
            && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some()
            && !super::diagnostic_launch_enabled()
        {
            return Err(Error::Failed(
                "Steam launch changes are disabled in this diagnostic profile".into(),
            ));
        }
        request_impl(root, request, output)
    })();
    let _ = crate::storage::write_json(output, &result);
}

#[cfg(any(all(target_os = "linux", target_arch = "x86_64"), test))]
fn verify_linux_launch_code<'a>(
    code: &[u8],
    code_addr: usize,
    read_cstr: impl Fn(usize) -> Option<&'a [u8]>,
) -> bool {
    let mut saw_interface = false;
    let mut saw_method = false;
    for i in 0..code.len().saturating_sub(6) {
        if matches!(code[i], 0x48 | 0x4c) && code[i + 1] == 0x8d && (code[i + 2] & 0xc7) == 0x05 {
            let disp = i32::from_le_bytes(code[i + 3..i + 7].try_into().unwrap()) as isize;
            let Some(target) = code_addr.checked_add_signed(i as isize + 7 + disp) else {
                continue;
            };
            if let Some(text) = read_cstr(target) {
                saw_interface |= text == b"IClientAppManager";
                saw_method |= text == b"LaunchApp";
            }
        }
    }
    let writes_and_reads_u64 = code
        .windows(5)
        .filter(|w| *w == [0xba, 0x08, 0, 0, 0])
        .count()
        == 2;
    let writes_u32_fields = code
        .windows(5)
        .filter(|w| *w == [0xba, 0x04, 0, 0, 0])
        .count()
        == 5;
    let head = &code[..code.len().min(180)];
    let derefs_game_id_ptr = code.len() >= 160
        && (head.windows(3).any(|w| w == [0x48, 0x8b, 0x06])
            || (code[..48].windows(3).any(|w| {
                matches!(
                    w,
                    [0x49, 0x89, 0xf6]
                        | [0x49, 0x89, 0xf7]
                        | [0x49, 0x89, 0xf5]
                        | [0x49, 0x89, 0xf4]
                        | [0x48, 0x89, 0xf3]
                )
            }) && head.windows(3).any(|w| {
                matches!(
                    w,
                    [0x49, 0x8b, 0x06]
                        | [0x49, 0x8b, 0x07]
                        | [0x48, 0x8b, 0x03]
                        | [0x49, 0x8b, 0x04]
                        | [0x49, 0x8b, 0x45]
                )
            })));
    saw_interface && saw_method && writes_and_reads_u64 && writes_u32_fields && derefs_game_id_ptr
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn verify_windows_launch_code<'a>(
    code: &[u8],
    code_rva: usize,
    read_cstr: impl Fn(usize) -> Option<&'a [u8]>,
) -> bool {
    let mut saw_interface = false;
    let mut saw_method = false;
    for i in 0..code.len().saturating_sub(6) {
        if matches!(code[i], 0x48 | 0x4c) && code[i + 1] == 0x8d && (code[i + 2] & 0xc7) == 0x05 {
            let disp = i32::from_le_bytes(code[i + 3..i + 7].try_into().unwrap()) as isize;
            let Some(target_rva) = code_rva.checked_add_signed(i as isize + 7 + disp) else {
                continue;
            };
            if let Some(text) = read_cstr(target_rva) {
                saw_interface |= text == b"IClientAppManager";
                saw_method |= text == b"LaunchApp";
            }
        }
    }
    let writes_and_reads_u64 = code
        .windows(6)
        .filter(|w| *w == [0x41, 0xb8, 0x08, 0, 0, 0])
        .count()
        == 2;
    let writes_u32_fields = code
        .windows(6)
        .filter(|w| *w == [0x41, 0xb8, 0x04, 0, 0, 0])
        .count()
        == 5;
    let derefs_game_id_ptr = code.len() >= 160
        && code[..48].windows(3).any(|w| w == [0x48, 0x8b, 0xda])
        && code[..160].windows(3).any(|w| w == [0x48, 0x8b, 0x03]);
    saw_interface && saw_method && writes_and_reads_u64 && writes_u32_fields && derefs_game_id_ptr
}

const LAUNCH_APP_RESULT_CALLBACK: i32 = 0x13610b;
#[cfg(windows)]
const LAUNCH_APP_RESULT_SIZE: usize = 0x210;
#[cfg(not(windows))]
const LAUNCH_APP_RESULT_SIZE: usize = 0x20c;

fn launch_error_description(error: u32) -> Option<&'static str> {
    Some(match error {
        5 => "no license for this game",
        6 => "Steam is not connected",
        8 => "game content is still encrypted",
        9 => "app configuration unavailable",
        10 => "disk read error",
        11 => "disk write error",
        12 => "not enough free disk space",
        13 => "corrupt content files",
        15 => "invalid install path",
        16 => "this game is already running",
        18 => "this game is not installed",
        19 => "an update is required",
        20 => "Steam is busy",
        22 => "invalid app configuration",
        25 => "this game is not released yet",
        26 => "region restricted",
        28 => "missing executable",
        29 => "invalid platform",
        33 => "shared library is locked",
        34 => "purchase pending",
        35 => "another Steam session is currently playing",
        38 => "missing file privileges",
        39 => "content file locked",
        40 => "content unavailable",
        41 => "requires a 64-bit operating system",
        42 => "missing downloaded files",
        44 => "site license locked",
        45 => "blocked by parental controls",
        46 => "failed to start game process",
        47 => "Steam client is outdated",
        48 => "allowed playtime exceeded",
        49 => "Steam files are corrupt",
        50 => "missing content files",
        51 => "compatibility tool configuration failed",
        52 => "install drive is unmounted",
        53 => "invalid install disk",
        _ => return None,
    })
}

fn launch_error_message(error: u32, detail: Option<&str>) -> String {
    match (launch_error_description(error), detail) {
        (Some(reason), Some(detail)) => {
            format!("Steam could not start the game: {reason} ({detail})")
        }
        (Some(reason), None) => format!("Steam could not start the game: {reason}"),
        (None, Some(detail)) => {
            format!("Steam could not start the game: {detail} (error {error})")
        }
        (None, None) => format!("Steam could not start the game (error {error})"),
    }
}

fn launch_app_result(error: u32, detail: Option<&str>, wait_for_logon: bool) -> Result<(), Error> {
    match error {
        0 => Ok(()),
        6 | 9 | 20 if wait_for_logon => Err(Error::AppNotReady),
        19 | 22 | 33 | 35 | 44 => Err(Error::Unavailable(launch_error_message(error, detail))),
        _ => Err(Error::Failed(launch_error_message(error, detail))),
    }
}

#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
fn request_impl(_: &Path, _: Request, _: &Path) -> Result<Option<String>, Error> {
    Err(Error::Unavailable(
        "Steam's launch helper is not available on this platform".into(),
    ))
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn request_impl(root: &Path, request: Request, output: &Path) -> Result<Option<String>, Error> {
    use crate::steam_ipc::proxy::{self, ModuleMap, Object, method};
    use std::ffi::{CStr, CString, c_char, c_void};
    #[cfg(unix)]
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    unsafe {
        let library = crate::steam_ipc::client_library(root).map_err(Error::Unavailable)?;
        let create: libloading::Symbol<unsafe extern "C" fn(*const c_char, *mut i32) -> Object> =
            library
                .get(b"CreateInterface\0")
                .map_err(|e| Error::Unavailable(e.to_string()))?;
        let client = create(c"SteamClient017".as_ptr(), std::ptr::null_mut());
        let engine = create(
            c"CLIENTENGINE_INTERFACE_VERSION005".as_ptr(),
            std::ptr::null_mut(),
        );
        if client.is_null() || engine.is_null() {
            return Err(Error::Unavailable(
                "Steam's client interface is unavailable".into(),
            ));
        }
        struct Session {
            client: Object,
            pipe: i32,
            user: i32,
        }
        impl Drop for Session {
            fn drop(&mut self) {
                unsafe {
                    if self.user != 0 {
                        method::<unsafe extern "C" fn(Object, i32, i32)>(self.client, 4)(
                            self.client,
                            self.pipe,
                            self.user,
                        );
                    }
                    if self.pipe != 0 {
                        method::<unsafe extern "C" fn(Object, i32) -> bool>(self.client, 1)(
                            self.client,
                            self.pipe,
                        );
                    }
                }
            }
        }
        let mut session = Session {
            client,
            pipe: method::<unsafe extern "C" fn(Object) -> i32>(client, 0)(client),
            user: 0,
        };
        if session.pipe == 0 {
            return Err(Error::NotRunning);
        }
        session.user =
            method::<unsafe extern "C" fn(Object, i32) -> i32>(client, 2)(client, session.pipe);
        if session.user == 0 {
            return Err(Error::NotReady);
        }
        type GetInterface = unsafe extern "C" fn(Object, i32, i32, *const c_char) -> Object;
        let user = method::<GetInterface>(client, 5)(
            client,
            session.user,
            session.pipe,
            c"SteamUser019".as_ptr(),
        );
        if user.is_null() {
            return Err(Error::Unavailable(
                "Steam's user interface is unavailable".into(),
            ));
        }
        #[cfg(target_os = "linux")]
        let steam_id = method::<unsafe extern "C" fn(Object) -> u64>(user, 2)(user);
        #[cfg(windows)]
        let steam_id = {
            let mut id = 0u64;
            method::<unsafe extern "C" fn(Object, *mut u64) -> *mut u64>(user, 2)(user, &mut id);
            id
        };
        if steam_id == 0 {
            return Err(Error::NotReady);
        }
        let logged_on = method::<unsafe extern "C" fn(Object) -> bool>(user, 1)(user);
        let verify_launch_ready = |appid: u32,
                                   installed_at: Option<PathBuf>,
                                   wait_for_logon: bool|
         -> Result<(), Error> {
            if appid == 0 {
                return Err(Error::Failed("Invalid Steam app ID".into()));
            }
            if wait_for_logon && !logged_on {
                return Err(Error::NotReady);
            }
            if let Some(expected) = installed_at {
                // The client library can connect to Steam across a PID namespace.
                // Verify the live session sees the selected game installation.
                let apps = method::<GetInterface>(client, 15)(
                    client,
                    session.user,
                    session.pipe,
                    c"STEAMAPPS_INTERFACE_VERSION008".as_ptr(),
                );
                type Subscribed = unsafe extern "C" fn(Object, u32) -> bool;
                type IsInstalled = unsafe extern "C" fn(Object, u32) -> bool;
                type InstallDir = unsafe extern "C" fn(Object, u32, *mut c_char, u32) -> u32;
                let mismatch = || {
                    Error::Unavailable(
                        "The running Steam session does not recognize this installation".into(),
                    )
                };
                let not_ready = || {
                    if logged_on {
                        Error::AppNotReady
                    } else {
                        Error::NotReady
                    }
                };
                if apps.is_null() {
                    return Err(mismatch());
                }
                if !method::<IsInstalled>(apps, 19)(apps, appid) {
                    return Err(not_ready());
                }
                let mut path = [0u8; 4096];
                let len = method::<InstallDir>(apps, 18)(
                    apps,
                    appid,
                    path.as_mut_ptr().cast(),
                    path.len() as u32,
                ) as usize;
                if len == 0 || len >= path.len() {
                    return Err(not_ready());
                }
                let reported = CStr::from_bytes_until_nul(&path).map_err(|_| mismatch())?;
                #[cfg(unix)]
                let reported = Path::new(OsStr::from_bytes(reported.to_bytes()));
                #[cfg(windows)]
                let reported = Path::new(reported.to_str().map_err(|_| mismatch())?);
                let Ok(reported) = reported.canonicalize() else {
                    return Err(mismatch());
                };
                let same_dir = if cfg!(windows) {
                    reported
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&expected.to_string_lossy())
                } else {
                    reported == expected
                };
                if !same_dir {
                    return Err(mismatch());
                }
                if wait_for_logon && !method::<Subscribed>(apps, 6)(apps, appid) {
                    return Err(Error::AppNotReady);
                }
            }
            Ok(())
        };
        type Get = unsafe extern "C" fn(Object, i32, i32) -> Object;
        let (appid, change) = match request {
            Request::Read { appid } => (appid, None),
            Request::Set {
                appid,
                expected,
                value,
            } => (appid, Some((expected, value))),
            Request::Ready {
                appid,
                installed_at,
                wait_for_logon,
            } => {
                verify_launch_ready(appid, installed_at, wait_for_logon)?;
                return Ok(None);
            }
            Request::Launch {
                appid,
                args,
                installed_at,
                wait_for_logon,
            } => {
                verify_launch_ready(appid, installed_at, wait_for_logon)?;
                let manager = method::<Get>(engine, 43)(engine, session.user, session.pipe);
                let Some(map) = proxy::identity(
                    manager,
                    b"20IClientAppManagerMap",
                    b".?AVIClientAppManagerMap@@",
                )
                .then(|| ModuleMap::for_object(manager))
                .flatten() else {
                    return Err(Error::Unavailable(
                        "Steam's launch interface changed".into(),
                    ));
                };
                let Some(launch_slot) = proxy::find_verified_slot(
                    manager,
                    &map,
                    b"IClientAppManager",
                    b"LaunchApp",
                    2,
                    32,
                ) else {
                    return Err(Error::Unavailable(
                        "Steam's launch interface changed".into(),
                    ));
                };
                let launch_verified =
                    proxy::slot_code(manager, launch_slot, &map, 512).is_some_and(
                        |(fn_addr, code)| {
                            let read = |addr| map.read_cstr(addr, 64);
                            #[cfg(target_os = "linux")]
                            {
                                verify_linux_launch_code(code, fn_addr, read)
                            }
                            #[cfg(windows)]
                            {
                                verify_windows_launch_code(code, fn_addr, read)
                            }
                        },
                    );
                if !launch_verified {
                    return Err(Error::Unavailable(
                        "Steam's launch interface changed".into(),
                    ));
                }
                let game_id = appid as u64;
                let args = CString::new(args)
                    .map_err(|_| Error::Failed("Invalid game launch arguments".into()))?;
                // Record that a request may be in flight before handing it to Steam.
                // The caller can safely fall back after a helper failure only while
                // this file is still empty.
                fs::write(output, b"submitting").map_err(|e| Error::Failed(e.to_string()))?;
                type Launch =
                    unsafe extern "C" fn(Object, *const u64, u32, u32, *const c_char) -> u64;
                // Launch option 0 is the client's default; 300 denotes its
                // command-line launcher. Steam owns the runtime and process.
                let api_call = method::<Launch>(manager, launch_slot)(
                    manager,
                    &game_id,
                    0,
                    300,
                    args.as_ptr(),
                );
                if api_call == 0 {
                    return Err(if wait_for_logon {
                        Error::AppNotReady
                    } else {
                        Error::Failed("Steam rejected the game launch".into())
                    });
                }
                type GetUtils = unsafe extern "C" fn(Object, i32, *const c_char) -> Object;
                let utils =
                    method::<GetUtils>(client, 9)(client, session.pipe, c"SteamUtils007".as_ptr());
                if !utils.is_null() {
                    type RunFrame = unsafe extern "C" fn(Object);
                    type IsCompleted = unsafe extern "C" fn(Object, u64, *mut bool) -> bool;
                    type GetResult =
                        unsafe extern "C" fn(Object, u64, *mut c_void, i32, i32, *mut bool) -> bool;
                    let deadline = Instant::now() + Duration::from_secs(10);
                    let mut failed = false;
                    while Instant::now() < deadline {
                        method::<RunFrame>(client, 19)(client);
                        if method::<IsCompleted>(utils, 11)(utils, api_call, &mut failed) {
                            if !failed {
                                let mut payload = [0u8; LAUNCH_APP_RESULT_SIZE];
                                let ok = method::<GetResult>(utils, 13)(
                                    utils,
                                    api_call,
                                    payload.as_mut_ptr().cast(),
                                    payload.len() as i32,
                                    LAUNCH_APP_RESULT_CALLBACK,
                                    &mut failed,
                                );
                                if ok && !failed {
                                    let error =
                                        u32::from_le_bytes(payload[8..12].try_into().unwrap());
                                    let detail = CStr::from_bytes_until_nul(&payload[12..524])
                                        .ok()
                                        .and_then(|s| s.to_str().ok())
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty());
                                    launch_app_result(error, detail, wait_for_logon)?;
                                }
                            }
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
                return Ok(None);
            }
            Request::WorkshopSubscribe { appid, item }
            | Request::WorkshopUnsubscribe { appid, item } => {
                let subscribe = matches!(request, Request::WorkshopSubscribe { .. });
                if appid == 0 || item == 0 {
                    return Err(Error::Failed("Invalid Steam Workshop item".into()));
                }
                // Public, version-locked Steamworks interfaces (SteamClient017,
                // SteamUtils007, STEAMUGC_INTERFACE_VERSION003).
                type GetUtils = unsafe extern "C" fn(Object, i32, *const c_char) -> Object;
                type GetUgc = unsafe extern "C" fn(Object, i32, i32, *const c_char) -> Object;
                let utils = method::<GetUtils>(client, 9)(
                    client,
                    session.pipe,
                    c"SteamUtils007".as_ptr(),
                );
                let ugc = method::<GetUgc>(client, 26)(
                    client,
                    session.user,
                    session.pipe,
                    c"STEAMUGC_INTERFACE_VERSION003".as_ptr(),
                );
                if utils.is_null() || ugc.is_null() {
                    return Err(Error::Unavailable(
                        "Steam's Workshop interface is unavailable".into(),
                    ));
                }
                let bound_app = method::<unsafe extern "C" fn(Object) -> u32>(utils, 9)(utils);
                if bound_app != appid {
                    return Err(Error::Unavailable(
                        "Steam did not bind the Workshop session to this game".into(),
                    ));
                }
                type SubFn = unsafe extern "C" fn(Object, u64) -> u64;
                let slot = if subscribe { 25 } else { 26 };
                let api_call = method::<SubFn>(ugc, slot)(ugc, item);
                if api_call == 0 {
                    return Err(Error::Failed(
                        "Steam rejected the Workshop subscription change".into(),
                    ));
                }
                type RunFrame = unsafe extern "C" fn(Object);
                type IsCompleted = unsafe extern "C" fn(Object, u64, *mut bool) -> bool;
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut failed = false;
                let mut completed = false;
                while Instant::now() < deadline {
                    method::<RunFrame>(client, 19)(client);
                    if method::<IsCompleted>(utils, 11)(utils, api_call, &mut failed) {
                        completed = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if !completed {
                    return Err(Error::Failed(
                        "Timed out waiting for Steam to update the Workshop subscription".into(),
                    ));
                }
                if failed {
                    return Err(Error::Failed(
                        "Steam could not update the Workshop subscription".into(),
                    ));
                }
                return Ok(None);
            }
        };
        let config = method::<Get>(engine, 44)(engine, session.user, session.pipe);
        let config_unavailable = || {
            Error::Unavailable(
                "Steam's launch-options interface changed; no settings were modified".into(),
            )
        };
        if !proxy::identity(
            config,
            b"21IClientConfigStoreMap",
            b".?AVIClientConfigStoreMap@@",
        ) {
            return Err(config_unavailable());
        }
        let map = ModuleMap::for_object(config).ok_or_else(config_unavailable)?;
        let get_string = proxy::find_verified_slot(config, &map, b"IClientConfigStore", b"GetString", 5, 48)
            .ok_or_else(config_unavailable)?;
        let set_string = proxy::find_verified_slot(config, &map, b"IClientConfigStore", b"SetString", 13, 48)
            .ok_or_else(config_unavailable)?;
        let remove_key = proxy::find_verified_slot(config, &map, b"IClientConfigStore", b"RemoveKey", 16, 48)
            .ok_or_else(config_unavailable)?;
        let flush_to_disk = proxy::find_verified_slot(config, &map, b"IClientConfigStore", b"FlushToDisk", 18, 48)
            .ok_or_else(config_unavailable)?;
        if appid == 0 {
            return Err(Error::Failed("Invalid Steam app ID".into()));
        }
        let key = CString::new(format!("Software/Valve/Steam/apps/{appid}/LaunchOptions")).unwrap();
        type Read =
            unsafe extern "C" fn(Object, i32, *const c_char, *const c_char) -> *const c_char;
        let read = || -> Result<Option<String>, String> {
            let value = method::<Read>(config, get_string)(
                config,
                3,
                key.as_ptr(),
                c"__RAESIR_UNSET_LAUNCH_OPTIONS__".as_ptr(),
            );
            if value.is_null() {
                return Err("Steam did not return launch options".into());
            }
            let value = CStr::from_ptr(value).to_str().map_err(|e| e.to_string())?;
            if value.len() > 32768 {
                return Err("Steam launch options are too long".into());
            }
            Ok((value != "__RAESIR_UNSET_LAUNCH_OPTIONS__").then(|| value.to_owned()))
        };
        let Some((expected, value)) = change else {
            return read().map_err(Error::Failed);
        };
        (|| {
            if read()? != expected {
                return Err(
                    "Steam launch options changed; your changes were kept. Retry the launch."
                        .into(),
                );
            }
            let ok = if let Some(value) = &value {
                let value = CString::new(value.as_str()).map_err(|_| "Invalid launch options")?;
                method::<unsafe extern "C" fn(Object, i32, *const c_char, *const c_char) -> bool>(
                    config, set_string,
                )(config, 3, key.as_ptr(), value.as_ptr())
            } else {
                method::<unsafe extern "C" fn(Object, i32, *const c_char) -> bool>(
                    config, remove_key,
                )(config, 3, key.as_ptr())
            };
            if !ok || read()? != value {
                return Err("Steam did not accept the launch-options change".into());
            }
            if !method::<unsafe extern "C" fn(Object, bool) -> bool>(config, flush_to_disk)(
                config, false,
            ) {
                return Err("Steam could not save its launch options".into());
            }
            Ok(value)
        })()
        .map_err(Error::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_launch_args_follow_command_line_quoting_rules() {
        assert_eq!(join_windows_args(&[]).unwrap(), "");
        assert_eq!(
            join_windows_args(&["-console".into(), "-windowed".into()]).unwrap(),
            "-console -windowed"
        );
        assert_eq!(
            join_windows_args(&[
                "-mod".into(),
                r"C:\Games\My Mod\".into(),
                r#"say "hi""#.into(),
                "".into(),
            ])
            .unwrap(),
            r#"-mod "C:\Games\My Mod\\" "say \"hi\"" """#
        );
        assert!(join_windows_args(&["bad\0arg".into()]).is_err());
    }

    #[test]
    fn linux_launch_proxy_verifier_handles_rotated_wire_ids_and_rejects_abi_changes() {
        let mut code = vec![0x90u8; 440];
        code[0x0c..0x0f].copy_from_slice(&[0x49, 0x89, 0xf6]);
        for off in [0x66, 0x7c, 0xb3, 0xca, 0xec] {
            code[off..off + 5].copy_from_slice(&[0xba, 0x04, 0x00, 0x00, 0x00]);
        }
        code[0x92..0x95].copy_from_slice(&[0x49, 0x8b, 0x06]);
        code[0x99..0x9e].copy_from_slice(&[0xba, 0x08, 0x00, 0x00, 0x00]);
        code[0x1a0..0x1a5].copy_from_slice(&[0xba, 0x08, 0x00, 0x00, 0x00]);
        let code_addr = 0x1000usize;
        let disp_iface = (0x2020isize - (code_addr + 0x104 + 7) as isize) as i32;
        code[0x104..0x107].copy_from_slice(&[0x4c, 0x8d, 0x2d]);
        code[0x107..0x10b].copy_from_slice(&disp_iface.to_le_bytes());
        let disp_method = (0x2000isize - (code_addr + 0x112 + 7) as isize) as i32;
        code[0x112..0x115].copy_from_slice(&[0x4c, 0x8d, 0x05]);
        code[0x115..0x119].copy_from_slice(&disp_method.to_le_bytes());

        let lookup = |addr: usize| -> Option<&'static [u8]> {
            match addr {
                0x2000 => Some(b"LaunchApp"),
                0x2020 => Some(b"IClientAppManager"),
                _ => None,
            }
        };
        assert!(verify_linux_launch_code(&code, code_addr, lookup));

        assert!(!verify_linux_launch_code(&code, code_addr, |addr| match addr {
            0x2000 => Some(b"ShutdownApp"),
            0x2020 => Some(b"IClientAppManager"),
            _ => None,
        }));

        let mut extra_arg = code.clone();
        extra_arg[0xdc..0xe1].copy_from_slice(&[0xba, 0x04, 0x00, 0x00, 0x00]);
        assert!(!verify_linux_launch_code(&extra_arg, code_addr, lookup));

        let mut no_deref = code.clone();
        no_deref[0x92..0x95].copy_from_slice(&[0x90, 0x90, 0x90]);
        assert!(!verify_linux_launch_code(&no_deref, code_addr, lookup));
    }

    #[test]
    fn windows_launch_proxy_verifier_handles_rotated_wire_ids_and_rejects_abi_changes() {
        let mut code = vec![0x90u8; 320];
        // mov rbx, rdx
        code[0x14..0x17].copy_from_slice(&[0x48, 0x8b, 0xda]);
        // five 4-byte writes: handle, rotated method id, option, source, fencepost
        for off in [0x4f, 0x60, 0x95, 0xab, 0xd0] {
            code[off..off + 6].copy_from_slice(&[0x41, 0xb8, 0x04, 0x00, 0x00, 0x00]);
        }
        // deref *game_id (mov rax, [rbx]) + 8-byte write + 8-byte return read
        code[0x7b..0x7e].copy_from_slice(&[0x48, 0x8b, 0x03]);
        code[0x82..0x88].copy_from_slice(&[0x41, 0xb8, 0x08, 0x00, 0x00, 0x00]);
        code[0x110..0x116].copy_from_slice(&[0x41, 0xb8, 0x08, 0x00, 0x00, 0x00]);
        // lea rdi, [rip + disp] -> rva 0x2000 ("LaunchApp")
        let code_rva = 0x1000usize;
        let disp_method = (0x2000isize - (code_rva + 0xe0 + 7) as isize) as i32;
        code[0xe0..0xe3].copy_from_slice(&[0x48, 0x8d, 0x3d]);
        code[0xe3..0xe7].copy_from_slice(&disp_method.to_le_bytes());
        // lea r9, [rip + disp] -> rva 0x2020 ("IClientAppManager")
        let disp_iface = (0x2020isize - (code_rva + 0xf0 + 7) as isize) as i32;
        code[0xf0..0xf3].copy_from_slice(&[0x4c, 0x8d, 0x0d]);
        code[0xf3..0xf7].copy_from_slice(&disp_iface.to_le_bytes());

        let lookup = |rva: usize| -> Option<&'static [u8]> {
            match rva {
                0x2000 => Some(b"LaunchApp"),
                0x2020 => Some(b"IClientAppManager"),
                _ => None,
            }
        };
        assert!(verify_windows_launch_code(&code, code_rva, lookup));

        // Wrong method name fails closed.
        assert!(!verify_windows_launch_code(&code, code_rva, |rva| match rva {
            0x2000 => Some(b"ShutdownApp"),
            0x2020 => Some(b"IClientAppManager"),
            _ => None,
        }));

        // Extra serialized u32 argument fails closed.
        let mut extra_arg = code.clone();
        extra_arg[0xbc..0xc2].copy_from_slice(&[0x41, 0xb8, 0x04, 0x00, 0x00, 0x00]);
        assert!(!verify_windows_launch_code(&extra_arg, code_rva, lookup));

        // Missing pointer dereference fails closed.
        let mut no_deref = code.clone();
        no_deref[0x7b..0x7e].copy_from_slice(&[0x90, 0x90, 0x90]);
        assert!(!verify_windows_launch_code(&no_deref, code_rva, lookup));
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    #[test]
    fn launch_distinguishes_startup_states_offline_mode_and_install_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let game_dir = dir.path().join("steamapps/common/Noita");
        let other_dir = dir.path().join("other/Noita");
        #[cfg(target_os = "linux")]
        fs::create_dir_all(dir.path().join("linux64")).unwrap();
        fs::create_dir_all(&game_dir).unwrap();
        fs::create_dir_all(&other_dir).unwrap();
        let game_dir = game_dir.canonicalize().unwrap();
        let other_dir = other_dir.canonicalize().unwrap();

        let source = dir.path().join("fixture.c");
        let library = if cfg!(windows) {
            dir.path().join("steamclient64.dll")
        } else {
            dir.path().join("linux64/steamclient.so")
        };
        fs::write(
            &source,
            r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct { void **vtable; } Object;
static Object client, engine, user, apps, manager, config, utils;
static void *client_table[20], *engine_table[45], *user_table[3], *apps_table[20], *manager_table[8], *config_table[24], *utils_table[14];
#ifdef _WIN32
struct ManagerInfo {
    void *type_vtable, *spare;
    char name[32];
    uint32_t locator[6];
};
static struct ManagerInfo manager_info = {
    .name = ".?AVIClientAppManagerMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct ManagerInfo, locator)},
};
static struct ManagerInfo config_info = {
    .name = ".?AVIClientConfigStoreMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct ManagerInfo, locator)},
};
#define MANAGER_RTTI manager_info.locator
#define CONFIG_RTTI config_info.locator
#else
static struct { void *unused; const char *name; } manager_info = {0, "20IClientAppManagerMap"};
static struct { void *unused; const char *name; } config_info = {0, "21IClientConfigStoreMap"};
#define MANAGER_RTTI &manager_info
#define CONFIG_RTTI &config_info
#endif

static const char *volatile sink_str = 0;
#define TAG_METHOD(iface, name) do { sink_str = iface; sink_str = name; } while (0)
__attribute__((used)) static const char launch_iface_str[] = "IClientAppManager";
__attribute__((used)) static const char launch_method_str[] = "LaunchApp";

static int f_pipe = 7, f_user = 8;
static uint64_t f_steam_id = 76561198000000000ULL;
static bool f_logged_on = true, f_installed = true, f_subscribed = true, f_accept_launch = true;
static char f_install_dir[4096] = "";
static uint32_t f_launches = 0;
static uint32_t f_launch_error = 0;
static char f_launch_detail[512] = "";
static bool f_has_launch_opts = false;
static char f_launch_opts[256] = "";
static uint32_t f_flushes = 0;

static int create_pipe(void *self) { return f_pipe; }
static bool release_pipe(void *self, int pipe) { return pipe == f_pipe; }
static int connect_user(void *self, int pipe) { return f_user; }
static void release_user(void *self, int pipe, int handle) {}
static void *get_user(void *self, int h, int p, const char *v) { return strcmp(v, "SteamUser019") == 0 ? &user : 0; }
static void *get_utils(void *self, int p, const char *v) { return strcmp(v, "SteamUtils007") == 0 ? &utils : 0; }
static void *get_apps(void *self, int h, int p, const char *v) { return strcmp(v, "STEAMAPPS_INTERFACE_VERSION008") == 0 ? &apps : 0; }
static void run_frame(void *self) {}
static bool is_api_call_completed(void *self, uint64_t call, bool *failed) {
    if (failed) *failed = false;
    return call == 1;
}
static bool get_api_call_result(void *self, uint64_t call, void *buf, int size, int expected, bool *failed) {
    if (failed) *failed = false;
    if (call != 1 || expected != 0x13610b || size < 524) return false;
    memset(buf, 0, (size_t)size);
    uint64_t gid = 881100;
    memcpy(buf, &gid, 8);
    memcpy((char *)buf + 8, &f_launch_error, 4);
    strncpy((char *)buf + 12, f_launch_detail, 511);
    return true;
}
static bool logged_on(void *self) { return f_logged_on; }
#ifdef _WIN32
static uint64_t *steam_id(void *self, uint64_t *out) { *out = f_steam_id; return out; }
#else
static uint64_t steam_id(void *self) { return f_steam_id; }
#endif
static bool subscribed(void *self, uint32_t app) { return app == 881100 && f_subscribed; }
static uint32_t install_dir(void *self, uint32_t app, char *out, uint32_t cap) {
    if (app != 881100 || !f_install_dir[0]) return 0;
    size_t len = strlen(f_install_dir) + 1;
    if (len > cap) return 0;
    memcpy(out, f_install_dir, len);
    return (uint32_t)len;
}
static bool is_installed(void *self, uint32_t app) { return app == 881100 && f_installed; }
static void *get_manager(void *self, int h, int p) { return &manager; }
static void *get_config(void *self, int h, int p) { return &config; }

static const char *cfg_get_string(void *self, int store, const char *key, const char *def) {
    (void)self;
    TAG_METHOD("IClientConfigStore", "GetString");
    if (store != 3 || !key) return def;
    return f_has_launch_opts ? f_launch_opts : def;
}
static bool cfg_set_string(void *self, int store, const char *key, const char *val) {
    (void)self;
    TAG_METHOD("IClientConfigStore", "SetString");
    if (store != 3 || !key || !val) return false;
    strncpy(f_launch_opts, val, sizeof(f_launch_opts) - 1);
    f_launch_opts[sizeof(f_launch_opts) - 1] = 0;
    f_has_launch_opts = true;
    return true;
}
static bool cfg_remove_key(void *self, int store, const char *key) {
    (void)self;
    TAG_METHOD("IClientConfigStore", "RemoveKey");
    if (store != 3 || !key) return false;
    f_has_launch_opts = false;
    f_launch_opts[0] = 0;
    return true;
}
static bool cfg_flush(void *self, bool force) {
    (void)self; (void)force;
    TAG_METHOD("IClientConfigStore", "FlushToDisk");
    f_flushes++;
    return true;
}

__attribute__((used, noinline)) static uint64_t launch_body(void *self, const uint64_t *gid, uint32_t opt, uint32_t src, const char *args) {
    if (*gid != 881100 || opt != 0 || src != 300) abort();
    if (!f_accept_launch) return 0;
    f_launches++;
    return 1;
}
__attribute__((naked, noinline)) static uint64_t launch_map(void *self, const uint64_t *gid, uint32_t opt, uint32_t src, const char *args) {
#ifdef _WIN32
    __asm__(
        "jmp launch_body\n"
        ".byte 0x48, 0x8b, 0xda\n"
        ".byte 0x41, 0xb8, 4, 0, 0, 0\n"
        ".byte 0x41, 0xb8, 4, 0, 0, 0\n"
        ".byte 0x48, 0x8b, 0x03\n"
        ".byte 0x41, 0xb8, 8, 0, 0, 0\n"
        ".byte 0x41, 0xb8, 4, 0, 0, 0\n"
        ".byte 0x41, 0xb8, 4, 0, 0, 0\n"
        ".byte 0x41, 0xb8, 4, 0, 0, 0\n"
        "lea launch_iface_str(%rip), %rax\n"
        "lea launch_method_str(%rip), %rax\n"
        ".rept 128\nnop\n.endr\n"
        ".byte 0x41, 0xb8, 8, 0, 0, 0\n"
    );
#else
    __asm__(
        "jmp launch_body\n"
        ".byte 0x49, 0x89, 0xf6\n"
        ".byte 0xba, 4, 0, 0, 0\n"
        ".byte 0xba, 4, 0, 0, 0\n"
        ".byte 0x49, 0x8b, 0x06\n"
        ".byte 0xba, 8, 0, 0, 0\n"
        ".byte 0xba, 4, 0, 0, 0\n"
        ".byte 0xba, 4, 0, 0, 0\n"
        ".byte 0xba, 4, 0, 0, 0\n"
        "lea launch_iface_str(%rip), %rax\n"
        "lea launch_method_str(%rip), %rax\n"
        ".rept 128\nnop\n.endr\n"
        ".byte 0xba, 8, 0, 0, 0\n"
    );
#endif
}

void fixture_set(int pipe, int u, uint64_t sid, bool online, bool inst, bool sub, bool accept, const char *path) {
    f_pipe = pipe; f_user = u; f_steam_id = sid;
    f_logged_on = online; f_installed = inst; f_subscribed = sub; f_accept_launch = accept;
    f_launch_error = 0; f_launch_detail[0] = 0;
    strncpy(f_install_dir, path ? path : "", sizeof(f_install_dir) - 1);
    f_install_dir[sizeof(f_install_dir) - 1] = 0;
}
void fixture_set_launch_result(uint32_t err, const char *detail) {
    f_launch_error = err;
    strncpy(f_launch_detail, detail ? detail : "", sizeof(f_launch_detail) - 1);
    f_launch_detail[sizeof(f_launch_detail) - 1] = 0;
}
uint32_t fixture_launches(void) { return f_launches; }
uint32_t fixture_flushes(void) { return f_flushes; }

void *CreateInterface(const char *version, int *result) {
    client_table[0] = create_pipe; client_table[1] = release_pipe;
    client_table[2] = connect_user; client_table[4] = release_user;
    client_table[5] = get_user; client_table[9] = get_utils;
    client_table[15] = get_apps; client_table[19] = run_frame;
    user_table[1] = logged_on; user_table[2] = steam_id;
    apps_table[6] = subscribed; apps_table[18] = install_dir; apps_table[19] = is_installed;
    utils_table[11] = is_api_call_completed; utils_table[13] = get_api_call_result;
    engine_table[43] = get_manager;
    engine_table[44] = get_config;
    manager_table[0] = MANAGER_RTTI;
    manager_table[4] = launch_map;
    config_table[0] = CONFIG_RTTI;
    config_table[7] = cfg_get_string;
    config_table[15] = cfg_set_string;
    config_table[18] = cfg_remove_key;
    config_table[20] = cfg_flush;
    client.vtable = client_table; engine.vtable = engine_table;
    user.vtable = user_table; apps.vtable = apps_table;
    utils.vtable = utils_table;
    manager.vtable = &manager_table[1];
    config.vtable = &config_table[1];
    if (strcmp(version, "SteamClient017") == 0) return &client;
    if (strcmp(version, "CLIENTENGINE_INTERFACE_VERSION005") == 0) return &engine;
    return 0;
}
"#,
        )
        .unwrap();
        let status = Command::new("cc")
            .args(["-shared", "-fPIC", "-o"])
            .arg(&library)
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());

        let lib = unsafe { libloading::Library::new(&library).unwrap() };
        let set: libloading::Symbol<
            unsafe extern "C" fn(i32, i32, u64, bool, bool, bool, bool, *const std::ffi::c_char),
        > = unsafe { lib.get(b"fixture_set\0").unwrap() };
        let set_launch_result: libloading::Symbol<
            unsafe extern "C" fn(u32, *const std::ffi::c_char),
        > = unsafe { lib.get(b"fixture_set_launch_result\0").unwrap() };
        let launches: libloading::Symbol<unsafe extern "C" fn() -> u32> =
            unsafe { lib.get(b"fixture_launches\0").unwrap() };
        let flushes: libloading::Symbol<unsafe extern "C" fn() -> u32> =
            unsafe { lib.get(b"fixture_flushes\0").unwrap() };

        let game_c = std::ffi::CString::new(game_dir.to_str().unwrap()).unwrap();
        let other_c = std::ffi::CString::new(other_dir.to_str().unwrap()).unwrap();
        let empty_c = std::ffi::CString::new("").unwrap();
        let out = tempfile::NamedTempFile::new().unwrap();
        let ready = |wait_for_logon| {
            request_impl(
                dir.path(),
                Request::Ready {
                    appid: 881100,
                    installed_at: Some(game_dir.clone()),
                    wait_for_logon,
                },
                out.path(),
            )
        };
        let run = |wait_for_logon| {
            request_impl(
                dir.path(),
                Request::Launch {
                    appid: 881100,
                    args: String::new(),
                    installed_at: Some(game_dir.clone()),
                    wait_for_logon,
                },
                out.path(),
            )
        };

        unsafe {
            set(0, 0, 0, false, false, false, true, empty_c.as_ptr());
            assert_eq!(run(false), Err(Error::NotRunning));

            set(7, 0, 0, false, false, false, true, empty_c.as_ptr());
            assert_eq!(run(false), Err(Error::NotReady));

            set(7, 8, 0, false, false, false, true, empty_c.as_ptr());
            assert_eq!(run(true), Err(Error::NotReady));

            set(7, 8, 12345, false, false, false, true, empty_c.as_ptr());
            assert_eq!(run(false), Err(Error::NotReady));
            assert_eq!(run(true), Err(Error::NotReady));

            set(7, 8, 12345, false, true, false, true, game_c.as_ptr());
            assert_eq!(ready(true), Err(Error::NotReady));
            assert_eq!(ready(false), Ok(None));
            assert_eq!(launches(), 0);
            assert_eq!(run(true), Err(Error::NotReady));
            assert_eq!(run(false), Ok(None));
            assert_eq!(launches(), 1);

            set(7, 8, 12345, true, false, false, true, empty_c.as_ptr());
            assert_eq!(run(true), Err(Error::AppNotReady));

            set(7, 8, 12345, true, true, false, true, game_c.as_ptr());
            assert_eq!(run(true), Err(Error::AppNotReady));

            set(7, 8, 12345, true, true, true, false, game_c.as_ptr());
            assert_eq!(run(true), Err(Error::AppNotReady));
            assert!(matches!(run(false), Err(Error::Failed(_))));

            set(7, 8, 12345, true, true, true, true, other_c.as_ptr());
            assert!(matches!(run(true), Err(Error::Unavailable(_))));

            set(7, 8, 12345, true, true, true, true, game_c.as_ptr());
            assert_eq!(ready(true), Ok(None));
            assert_eq!(launches(), 1);
            assert_eq!(run(true), Ok(None));
            assert_eq!(launches(), 2);

            set_launch_result(35, empty_c.as_ptr());
            assert!(matches!(run(false), Err(Error::Unavailable(_))));

            set_launch_result(22, empty_c.as_ptr());
            assert!(matches!(run(false), Err(Error::Unavailable(_))));

            set_launch_result(20, empty_c.as_ptr());
            assert_eq!(run(true), Err(Error::AppNotReady));

            let missing_exe = std::ffi::CString::new("TyrClient.exe").unwrap();
            set_launch_result(28, missing_exe.as_ptr());
            assert_eq!(
                run(false),
                Err(Error::Failed(
                    "Steam could not start the game: missing executable (TyrClient.exe)".into()
                ))
            );

            assert_eq!(
                request_impl(dir.path(), Request::Read { appid: 881100 }, out.path()),
                Ok(None)
            );
            assert_eq!(
                request_impl(
                    dir.path(),
                    Request::Set {
                        appid: 881100,
                        expected: None,
                        value: Some("MANGOHUD=1 %command%".into()),
                    },
                    out.path(),
                ),
                Ok(Some("MANGOHUD=1 %command%".into()))
            );
            assert_eq!(flushes(), 1);
            assert_eq!(
                request_impl(dir.path(), Request::Read { appid: 881100 }, out.path()),
                Ok(Some("MANGOHUD=1 %command%".into()))
            );
            assert_eq!(
                request_impl(
                    dir.path(),
                    Request::Set {
                        appid: 881100,
                        expected: Some("MANGOHUD=1 %command%".into()),
                        value: None,
                    },
                    out.path(),
                ),
                Ok(None)
            );
            assert_eq!(flushes(), 2);
            assert_eq!(
                request_impl(dir.path(), Request::Read { appid: 881100 }, out.path()),
                Ok(None)
            );
        }
    }
}
