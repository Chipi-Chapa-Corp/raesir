//! A disposable IPC helper for Steam-owned launches and temporary launch options.
//! Signatures: OpenSteamClient/OpenSteamworks Generated/IClientConfigStore.cs and
//! IClientAppManager.cs. The proxy markers below were checked against the local
//! Linux Steam client before enabling mutations; an unknown ABI fails closed.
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
    Launch {
        appid: u32,
        args: String,
        #[serde(default)]
        installed_at: Option<PathBuf>,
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

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Error {
    NotReady,
    Unavailable(String),
    Failed(String),
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        match error {
            Error::NotReady => "Finish signing in to Steam, then retry the launch".into(),
            Error::Unavailable(message) | Error::Failed(message) => message,
        }
    }
}

pub(crate) fn launch_app(
    root: &Path,
    appid: u32,
    args: &[String],
    installed_at: Option<&Path>,
) -> Result<(), Error> {
    let args = shlex::try_join(args.iter().map(String::as_str))
        .map_err(|e| Error::Failed(e.to_string()))?;
    call(
        root,
        Request::Launch {
            appid,
            args,
            installed_at: installed_at.map(Path::to_path_buf),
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
        if matches!(request, Request::Launch { .. })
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
        if !matches!(&request, Request::Read { .. })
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

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn request_impl(_: &Path, _: Request, _: &Path) -> Result<Option<String>, Error> {
    Err(Error::Unavailable(
        "Steam's launch helper is not available on this platform".into(),
    ))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn request_impl(root: &Path, request: Request, output: &Path) -> Result<Option<String>, Error> {
    use std::{
        ffi::{CStr, CString, OsStr, c_char, c_void},
        os::unix::ffi::OsStrExt,
    };
    type Object = *mut c_void;
    unsafe fn method<T: Copy>(object: Object, slot: usize) -> T {
        unsafe { std::mem::transmute_copy(&*(*(object as *const *const *const c_void)).add(slot)) }
    }
    unsafe fn identity(object: Object, name: &[u8]) -> bool {
        if object.is_null() {
            return false;
        }
        unsafe {
            let table = *(object as *const *const *const c_void);
            let info = *table.sub(1) as *const *const c_char;
            CStr::from_ptr(*info.add(1)).to_bytes() == name
        }
    }
    unsafe fn signature(object: Object, slot: usize, ids: [u32; 2]) -> bool {
        unsafe {
            let ptr: *const u8 = method(object, slot);
            let bytes = std::slice::from_raw_parts(ptr, 512);
            ids.iter()
                .all(|id| bytes.windows(4).any(|b| b == id.to_le_bytes()))
        }
    }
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
            return Err(Error::NotReady);
        }
        session.user =
            method::<unsafe extern "C" fn(Object, i32) -> i32>(client, 2)(client, session.pipe);
        if session.user == 0 {
            return Err(Error::NotReady);
        }
        type Get = unsafe extern "C" fn(Object, i32, i32) -> Object;
        let (appid, change) = match request {
            Request::Read { appid } => (appid, None),
            Request::Set {
                appid,
                expected,
                value,
            } => (appid, Some((expected, value))),
            Request::Launch {
                appid,
                args,
                installed_at,
            } => {
                if appid == 0 {
                    return Err(Error::Failed("Invalid Steam app ID".into()));
                }
                if let Some(expected) = installed_at {
                    // The client library can connect to Steam across a PID namespace.
                    // Verify the live session sees the selected game installation.
                    type GetApps = unsafe extern "C" fn(Object, i32, i32, *const c_char) -> Object;
                    let apps = method::<GetApps>(client, 15)(
                        client,
                        session.user,
                        session.pipe,
                        c"STEAMAPPS_INTERFACE_VERSION008".as_ptr(),
                    );
                    type IsInstalled = unsafe extern "C" fn(Object, u32) -> bool;
                    type InstallDir = unsafe extern "C" fn(Object, u32, *mut c_char, u32) -> u32;
                    let mismatch = || {
                        Error::Unavailable(
                            "The running Steam session does not recognize this installation".into(),
                        )
                    };
                    if apps.is_null() || !method::<IsInstalled>(apps, 19)(apps, appid) {
                        return Err(mismatch());
                    }
                    let mut path = [0u8; 4096];
                    let len = method::<InstallDir>(apps, 18)(
                        apps,
                        appid,
                        path.as_mut_ptr().cast(),
                        path.len() as u32,
                    ) as usize;
                    if len == 0 || len >= path.len() {
                        return Err(mismatch());
                    }
                    let reported = CStr::from_bytes_until_nul(&path).map_err(|_| mismatch())?;
                    let reported = Path::new(OsStr::from_bytes(reported.to_bytes()));
                    if reported.canonicalize().ok().as_deref() != Some(expected.as_path()) {
                        return Err(mismatch());
                    }
                }
                let manager = method::<Get>(engine, 43)(engine, session.user, session.pipe);
                // The November 2026 client changed the wire IDs while retaining
                // slot 2 and the LaunchApp(game_id, option, source, args) ABI.
                const LAUNCH_PROFILES: [[u32; 2]; 2] =
                    [[0x0f248f48, 0x11440057], [0x0f248f7f, 0x1141c985]];
                if !identity(manager, b"20IClientAppManagerMap")
                    || !LAUNCH_PROFILES
                        .into_iter()
                        .any(|ids| signature(manager, 2, ids))
                {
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
                if method::<Launch>(manager, 2)(manager, &game_id, 0, 300, args.as_ptr()) == 0 {
                    return Err(Error::Failed("Steam rejected the game launch".into()));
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
        // GetString, SetString, RemoveKey, and FlushToDisk. Require a full
        // matching proxy profile across client versions.
        const CONFIG_SLOTS: [usize; 4] = [5, 13, 16, 18];
        const CONFIG_PROFILES: [[[u32; 2]; 4]; 2] = [
            [
                [0x51d86418, 0x5544d1ef],
                [0xb94bf8da, 0xbcc085d2],
                [0x92bb8526, 0x96348030],
                [0x49640c54, 0x4cdfbc69],
            ],
            [
                [0x51d86411, 0x55429adf],
                [0xb94bf8d1, 0xbcbe4ec0],
                [0x92bb8529, 0x9632492a],
                [0x49640c6d, 0x4cdd8579],
            ],
        ];
        if !identity(config, b"21IClientConfigStoreMap")
            || !CONFIG_PROFILES.into_iter().any(|profile| {
                CONFIG_SLOTS
                    .into_iter()
                    .zip(profile)
                    .all(|(slot, ids)| signature(config, slot, ids))
            })
        {
            return Err(Error::Unavailable(
                "Steam's launch-options interface changed; no settings were modified".into(),
            ));
        }
        if appid == 0 {
            return Err(Error::Failed("Invalid Steam app ID".into()));
        }
        let key = CString::new(format!("Software/Valve/Steam/apps/{appid}/LaunchOptions")).unwrap();
        type Read =
            unsafe extern "C" fn(Object, i32, *const c_char, *const c_char) -> *const c_char;
        let read = || -> Result<Option<String>, String> {
            let value = method::<Read>(config, 5)(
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
                    config, 13,
                )(config, 3, key.as_ptr(), value.as_ptr())
            } else {
                method::<unsafe extern "C" fn(Object, i32, *const c_char) -> bool>(config, 16)(
                    config,
                    3,
                    key.as_ptr(),
                )
            };
            if !ok || read()? != value {
                return Err("Steam did not accept the launch-options change".into());
            }
            if !method::<unsafe extern "C" fn(Object, bool) -> bool>(config, 18)(config, false) {
                return Err("Steam could not save its launch options".into());
            }
            Ok(value)
        })()
        .map_err(Error::Failed)
    }
}
