//! Steam-owned installs: a small, isolated bridge to the running client's app manager.
//!
//! This is a private client ABI, not the Steamworks game SDK. Never call it in the UI
//! process. The Linux bridge checks the interface identity and verified proxy markers
//! before using the current InstallApp(app, library, false) / UninstallApp(app) ABI.
//! Reference types/state flags: SteamRE/open-steamworks, AppsCommon.h. The current
//! signatures were checked against the Linux and Windows x64 client proxies.
use crate::{steam, vdf};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Install,
    Update,
    Uninstall,
    Move,
    Verify,
}

impl Operation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Uninstall => "uninstall",
            Self::Move => "move",
            Self::Verify => "verify",
        }
    }

    pub fn downloads(self) -> bool {
        self != Self::Uninstall
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Error {
    Unavailable,
    SignedOut,
    XboxSignInRequired,
    EpicV2SignInRequired,
    NotOwned,
    Running,
    Disk,
    Network,
    Busy,
    Rejected,
    PlatformUnavailable,
}

impl Error {
    pub fn message(self) -> &'static str {
        self.message_for("steam")
    }

    pub fn message_for(self, store: &str) -> &'static str {
        match (self, store) {
            (Self::Unavailable, "epic_v2") => {
                "Epic Games Launcher v2 controls are unavailable. Open Epic Games Launcher v2 to manage this game."
            }
            (Self::Unavailable, "xbox") => "Xbox installation controls are unavailable right now.",
            (Self::Unavailable, _) => {
                "Steam's background installation controls are unavailable. Open Steam to manage this game."
            }
            (Self::SignedOut, "epic_v2") => "Sign in to Epic Games Launcher v2 to continue.",
            (Self::SignedOut, "xbox") => "Sign in to Xbox again to continue.",
            (Self::SignedOut, _) => "Sign in to the local Steam client, then try again.",
            (Self::XboxSignInRequired, _) => "Sign in to Xbox again to continue.",
            (Self::EpicV2SignInRequired, _) => "Sign in to Epic Games Launcher v2 to continue.",
            (Self::NotOwned, "epic_v2") => {
                "This game is not available to the current Epic Games account."
            }
            (Self::NotOwned, "xbox") => {
                "This game is not available to the current Xbox account."
            }
            (Self::NotOwned, _) => "This game is not available to the current Steam account.",
            (Self::Running, _) => "Close the game before changing its installation.",
            (Self::Disk, "epic_v2") => {
                "Epic Games Launcher v2 could not write the game files. Check free space and permissions."
            }
            (Self::Disk, "xbox") => {
                "Xbox could not write the game files. Check free space and permissions."
            }
            (Self::Disk, _) => {
                "Steam could not write the game files. Check the library's free space and permissions."
            }
            (Self::Network, "epic_v2") => {
                "Epic Games Launcher v2 could not connect. Check your connection, then try again."
            }
            (Self::Network, "xbox") => {
                "Xbox could not connect. Check your connection, then try again."
            }
            (Self::Network, _) => "Steam could not connect. Check its connection, then try again.",
            (Self::Busy, "epic_v2") => {
                "Epic Games Launcher v2 is busy with this game. Wait for its current operation to finish."
            }
            (Self::Busy, "xbox") => {
                "Xbox is busy with this game. Wait for its current operation to finish."
            }
            (Self::Busy, _) => "Steam is busy with this game. Wait for its current operation to finish.",
            (Self::PlatformUnavailable, "epic_v2") => {
                "This game has no build available for this platform in Epic Games Launcher v2."
            }
            (Self::PlatformUnavailable, _) => "This game has no build available for this platform.",
            (Self::Rejected, "epic_v2") => "Epic Games Launcher v2 could not complete this request.",
            (Self::Rejected, "xbox") => "Xbox could not complete this request.",
            (Self::Rejected, _) => {
                "Steam could not complete this request. Check this game in Steam before retrying."
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub state: u32,
    pub library: u32,
    pub download_total: Option<u64>,
    pub downloaded: Option<u64>,
}

impl Status {
    pub fn progress(&self, operation: Operation) -> Progress {
        let done = self.downloaded.unwrap_or(0);
        let total = self.download_total.unwrap_or(0);
        let mut progress = state_progress(self.state as u64, 0, done, total, operation);
        // GetAppInstallState exposes aggregate Running/Queued bits, without the
        // manifest's detailed Downloading/Staging bits. Use the live stage counters
        // while the client is running this update, rather than calling it queued.
        if operation.downloads() && self.state & 256 != 0 && self.state & 512 == 0 && total > 0 {
            progress.phase = if done < total {
                Phase::Downloading
            } else {
                Phase::Installing
            };
            progress.percent = Some((done.saturating_mul(100) / total).min(100) as u8);
        }
        if progress.phase == Phase::Downloading && total > 0 {
            progress.downloaded_bytes = self.downloaded.filter(|&bytes| bytes <= total);
        }
        progress
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Available,
    Starting,
    Queued,
    Downloading,
    Installing,
    Paused,
    Removing,
    Complete,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub operation: Operation,
    pub phase: Phase,
    pub percent: Option<u8>,
    pub error: Option<Error>,
    #[serde(default)]
    pub controllable: bool,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloaded_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<u64>,
}

impl Progress {
    pub fn starting(operation: Operation) -> Self {
        Self {
            operation,
            phase: if operation.downloads() {
                Phase::Starting
            } else {
                Phase::Removing
            },
            percent: None,
            error: None,
            controllable: true,
            detail: None,
            downloaded_bytes: None,
            scheduled_at: None,
        }
    }
    pub fn active(&self) -> bool {
        !matches!(
            self.phase,
            Phase::Available | Phase::Complete | Phase::Failed
        )
    }
    pub fn blocks_play(&self) -> bool {
        self.active()
            || (self.phase == Phase::Available && self.controllable)
            || self.operation == Operation::Update && self.phase == Phase::Failed
    }
    pub fn label(&self) -> String {
        if let Some(detail) = &self.detail {
            return detail.clone();
        }
        if self.phase == Phase::Available
            && let Some(scheduled) = self.scheduled_at
        {
            let now = crate::util::unix_now();
            return schedule_label(scheduled.saturating_sub(now));
        }
        match self.phase {
            Phase::Available => if self.operation == Operation::Update {
                "Update"
            } else {
                "Install"
            }
            .into(),
            Phase::Starting => "Starting…".into(),
            Phase::Queued => "Queued".into(),
            Phase::Downloading => match self.operation {
                Operation::Move => self
                    .percent
                    .map(|p| format!("Moving {p}%"))
                    .unwrap_or_else(|| "Moving…".into()),
                Operation::Verify => self
                    .percent
                    .map(|p| format!("Verifying {p}%"))
                    .unwrap_or_else(|| "Verifying…".into()),
                _ => self
                    .percent
                    .map(|p| format!("Downloading {p}%"))
                    .unwrap_or_else(|| "Downloading…".into()),
            },
            Phase::Installing => match self.operation {
                Operation::Move => "Updating library…".into(),
                Operation::Verify => "Verifying…".into(),
                _ => "Installing…".into(),
            },
            Phase::Paused => "Paused".into(),
            Phase::Removing => "Uninstalling…".into(),
            Phase::Complete => match self.operation {
                Operation::Install => "Installed",
                Operation::Update => "Updated",
                Operation::Uninstall => "Uninstalled",
                Operation::Move => "Moved",
                Operation::Verify => "Verified",
            }
            .into(),
            Phase::Failed => match self.operation {
                Operation::Install => "Installation stopped",
                Operation::Update => "Update stopped",
                Operation::Uninstall => "Uninstall stopped",
                Operation::Move => "Move failed",
                Operation::Verify => "Verification failed",
            }
            .into(),
        }
    }
}

fn schedule_label(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, 0) => "Scheduled to start now".into(),
        (0, minutes) => format!("Scheduled in {minutes}m"),
        (hours, 0) => format!("Scheduled in {hours}h"),
        (hours, minutes) => format!("Scheduled in {hours}h {minutes}m"),
    }
}

/// Only inspect local libraries belonging to the selected client. Foreign drives
/// and unrelated clients' copies never participate in an installation operation.
pub fn libraries(root: &Path) -> Vec<(u32, PathBuf)> {
    let mut result = vec![(0, root.into())];
    if let Ok(text) = steam::read_text(&root.join("steamapps/libraryfolders.vdf"))
        && let Ok(value) = vdf::parse(&text)
        && let Some(entries) = value.get("libraryfolders").and_then(|v| v.entries())
    {
        for (index, value) in entries {
            if let (Ok(index), Some(path)) = (index.parse(), value.field("path")) {
                let path = PathBuf::from(path);
                if path.is_absolute() {
                    result.retain(|(i, _)| *i != index);
                    result.push((index, path));
                }
            }
        }
    }
    result.sort_by_key(|(index, _)| *index);
    result
}

/// Locate an existing install, retaining disconnected library paths so a lost
/// drive cannot be mistaken for a successful removal.
pub fn app_library(root: &Path, appid: u32) -> Option<PathBuf> {
    libraries(root)
        .into_iter()
        .map(|(_, path)| path)
        .find(|path| {
            path.join(format!("steamapps/appmanifest_{appid}.acf"))
                .is_file()
        })
}

pub fn progress(root: &Path, appid: u32, operation: Operation) -> Progress {
    let library = app_library(root, appid).unwrap_or_else(|| root.into());
    progress_in_library(&library, appid, operation)
}

pub fn installed_payload(root: &Path, appid: u32) -> bool {
    installed_app_dir(root, appid).is_some()
}

pub(crate) fn installed_app_dir(root: &Path, appid: u32) -> Option<PathBuf> {
    let library = app_library(root, appid)?;
    steam::read_text(&library.join(format!("steamapps/appmanifest_{appid}.acf")))
        .ok()
        .and_then(|text| vdf::parse(&text).ok())
        .and_then(|value| {
            value
                .get("AppState")
                .and_then(|app| app.field("installdir"))
                .map(str::to_string)
        })
        .filter(|name| {
            !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
        })
        .map(|name| library.join("steamapps/common").join(name))
        .filter(|path| path.is_dir())
}

pub fn progress_in_library(library: &Path, appid: u32, operation: Operation) -> Progress {
    let failed = || Progress {
        phase: Phase::Failed,
        error: Some(Error::Disk),
        ..Progress::starting(operation)
    };
    if !library.join("steamapps").is_dir() {
        return failed();
    }
    let path = library.join(format!("steamapps/appmanifest_{appid}.acf"));
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut state = Progress::starting(operation);
            if operation == Operation::Uninstall {
                state.phase = Phase::Complete;
            }
            return state;
        }
        Err(_) => return failed(),
    };
    if let Ok(value) = vdf::parse(&text)
        && let Some(app) = value.get("AppState")
        && app.field("appid").and_then(|s| s.parse::<u32>().ok()) == Some(appid)
    {
        let progress = manifest_progress(app, operation);
        if progress.phase == Phase::Complete {
            let present = app
                .field("installdir")
                .filter(|dir| {
                    !dir.is_empty()
                        && !dir.contains(['/', '\\', ':'])
                        && *dir != "."
                        && *dir != ".."
                })
                .is_some_and(|dir| library.join("steamapps/common").join(dir).is_dir());
            if !present {
                return failed();
            }
        }
        return progress;
    }
    // Steam rewrites these files; a partial snapshot is not a completed removal.
    Progress::starting(operation)
}

fn manifest_progress(app: &vdf::Value, operation: Operation) -> Progress {
    let number = |key| {
        app.field(key)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let mut progress = state_progress(
        number("StateFlags"),
        number("UpdateResult") as u32,
        number("BytesDownloaded"),
        number("BytesToDownload"),
        operation,
    );
    let now = crate::util::unix_now();
    let scheduled = number("ScheduledAutoUpdate");
    if progress.phase == Phase::Available && scheduled > now {
        progress.scheduled_at = Some(scheduled);
    }
    progress
}

fn state_progress(
    flags: u64,
    result: u32,
    downloaded: u64,
    total: u64,
    operation: Operation,
) -> Progress {
    let mut state = Progress::starting(operation);
    if operation == Operation::Uninstall {
        return state;
    }
    // Steam may report a suspended shader pass while scheduling the actual game.
    // Pauses and suspension are normal client state, not an error notification.
    state.phase = if operation == Operation::Update && flags & 2 != 0 && flags & !(2 | 4 | 64) == 0
    {
        Phase::Available
    } else if flags & 4 != 0 && flags & !(2 | 4 | 64) == 0 {
        Phase::Complete
    } else if flags & 512 != 0 {
        Phase::Paused
    } else if flags & 1048576 != 0 {
        Phase::Downloading
    } else if flags & (2097152 | 4194304 | 131072 | 524288 | 65536 | 262144) != 0 {
        Phase::Installing
    } else if flags & (256 | 1024) != 0 {
        Phase::Queued
    } else {
        Phase::Starting
    };
    if matches!(
        state.phase,
        Phase::Downloading | Phase::Installing | Phase::Paused
    ) && total > 0
    {
        state.percent = Some((downloaded.saturating_mul(100) / total).min(100) as u8);
    }
    if state.phase == Phase::Downloading && total > 0 && downloaded <= total {
        state.downloaded_bytes = Some(downloaded);
    }
    if !matches!(
        state.phase,
        Phase::Complete | Phase::Downloading | Phase::Installing
    ) && !matches!(result, 0..=4 | 14 | 20)
    {
        state.phase = Phase::Failed;
        state.error = Some(update_error(result));
    }
    state
}

fn update_error(code: u32) -> Error {
    match code {
        5 => Error::NotOwned,
        6 | 7 | 21 => Error::Network,
        10 | 11 | 15 | 30 => Error::Disk,
        16 => Error::Running,
        14 | 20 => Error::Busy,
        _ => Error::Rejected,
    }
}

/// Called by the executable before any UI initialization, in a disposable child.
pub fn helper(root: &Path, appid: u32, operation: &str, output: &Path) {
    let result = std::panic::catch_unwind(|| request(root, appid, operation))
        .unwrap_or(Err(Error::Unavailable));
    if let Ok(bytes) = serde_json::to_vec(&result) {
        let _ = fs::write(output, bytes);
    }
}

pub fn client_library_path(root: &Path) -> Option<PathBuf> {
    if !crate::steam_ipc::supported() {
        return None;
    }
    if cfg!(windows) {
        [
            root.join("steamclient64.dll"),
            root.join("bin").join("win64").join("steamclient64.dll"),
        ]
        .into_iter()
        .find(|path| path.is_file())
    } else {
        let path = root.join("linux64/steamclient.so");
        path.is_file().then_some(path)
    }
}

#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
fn request(_root: &Path, _appid: u32, _operation: &str) -> Result<Status, Error> {
    Err(Error::Unavailable)
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn request(root: &Path, appid: u32, operation: &str) -> Result<Status, Error> {
    use std::ffi::{CStr, c_char, c_void};
    type Object = *mut c_void;
    unsafe fn method<T: Copy>(object: Object, slot: usize) -> T {
        unsafe { std::mem::transmute_copy(&*(*(object as *const *const *const c_void)).add(slot)) }
    }
    unsafe fn identity(object: Object, linux_name: &[u8], windows_name: &[u8]) -> bool {
        if object.is_null() {
            return false;
        }
        unsafe {
            let table = *(object as *const *const *const c_void);
            #[cfg(target_os = "linux")]
            {
                let _ = windows_name;
                let info = *table.sub(1) as *const *const c_char;
                CStr::from_ptr(*info.add(1)).to_bytes() == linux_name
            }
            #[cfg(windows)]
            {
                let _ = linux_name;
                // MSVC x64 Complete Object Locator stores image-relative RTTI pointers.
                let locator = *table.sub(1) as *const u32;
                if locator.is_null() || *locator != 1 {
                    return false;
                }
                let image = (locator as *const u8).sub(*locator.add(5) as usize);
                let name = image.add(*locator.add(3) as usize + 16).cast::<c_char>();
                CStr::from_ptr(name).to_bytes() == windows_name
            }
        }
    }
    // Markers from the verified client proxies supplement the RTTI/slot checks.
    // Do not guess slots or invoke another signature after a client update.
    unsafe fn signature(object: Object, slot: usize, ids: [u32; 2]) -> bool {
        unsafe {
            let address: *const u8 = method(object, slot);
            let code = std::slice::from_raw_parts(address, 512);
            ids.iter()
                .all(|id| code.windows(4).any(|s| s == id.to_le_bytes()))
        }
    }
    if !matches!(
        operation,
        "probe"
            | "probe_online"
            | "status"
            | "install"
            | "uninstall"
            | "pause"
            | "resume"
            | "claim"
            | "claim_install"
    ) {
        return Err(Error::Rejected);
    }
    if matches!(
        operation,
        "install" | "uninstall" | "pause" | "resume" | "claim" | "claim_install"
    ) && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some()
    {
        return Err(Error::Unavailable);
    }
    unsafe {
        let library = crate::steam_ipc::client_library(root).map_err(|_| Error::Unavailable)?;
        let create: libloading::Symbol<unsafe extern "C" fn(*const c_char, *mut i32) -> Object> =
            library
                .get(b"CreateInterface\0")
                .map_err(|_| Error::Unavailable)?;
        let client = create(c"SteamClient017".as_ptr(), std::ptr::null_mut());
        let engine = create(
            c"CLIENTENGINE_INTERFACE_VERSION005".as_ptr(),
            std::ptr::null_mut(),
        );
        if client.is_null() || engine.is_null() {
            return Err(Error::Unavailable);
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
            return Err(Error::SignedOut);
        }
        session.user =
            method::<unsafe extern "C" fn(Object, i32) -> i32>(client, 2)(client, session.pipe);
        if session.user == 0 {
            return Err(Error::SignedOut);
        }
        type Get = unsafe extern "C" fn(Object, i32, i32, *const c_char) -> Object;
        let user =
            method::<Get>(client, 5)(client, session.user, session.pipe, c"SteamUser019".as_ptr());
        let apps = method::<Get>(client, 15)(
            client,
            session.user,
            session.pipe,
            c"STEAMAPPS_INTERFACE_VERSION008".as_ptr(),
        );
        if user.is_null() || apps.is_null() {
            return Err(Error::Unavailable);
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
            return Err(Error::SignedOut);
        }
        let logged_on = method::<unsafe extern "C" fn(Object) -> bool>(user, 1)(user);
        let manager = method::<Get>(engine, 43)(
            engine,
            session.user,
            session.pipe,
            c"CLIENTAPPMANAGER_INTERFACE_VERSION001".as_ptr(),
        );
        // InstallApp, UninstallApp, GetAppInstallState, GetAppLibraryFolder,
        // GetUpdateInfo, and ChangeAppDownloadQueuePlacement. Require a full
        // matching proxy profile. The November 2026 client changed the wire IDs
        // while retaining these slots, arguments, and the update record size.
        const SLOTS: [usize; 6] = [0, 1, 4, 82, 20, 56];
        const PROFILES: [[[u32; 2]; 6]; 2] = [
            [
                [0xdd9af16a, 0xdfc1c497],
                [0x4505e2cd, 0x47325f11],
                [0xeaf261b3, 0xed1250c4],
                [0x166ebab8, 0x18c97bb8],
                [0x27b7a56e, 0x29ecbed5],
                [0x9bd943b1, 0x9e250174],
            ],
            [
                [0xdd9af161, 0xdfbf8d85],
                [0x4505e2d4, 0x4730280f],
                [0xeaf26188, 0xed101990],
                [0x166ebaa1, 0x18c74498],
                [0x27b7a577, 0x29ea87d5],
                [0x9bd943ae, 0x9e22ca68],
            ],
        ];
        if !identity(
            manager,
            b"20IClientAppManagerMap",
            b".?AVIClientAppManagerMap@@",
        )
            || !PROFILES.into_iter().any(|profile| {
                SLOTS
                    .into_iter()
                    .zip(profile)
                    .all(|(slot, ids)| signature(manager, slot, ids))
            })
        {
            return Err(Error::Unavailable);
        }
        // The current proxy copies a 248-byte update-info record. Refuse another
        // output size before passing a buffer, even if the method IDs still match.
        let update_code: *const u8 = method(manager, 20);
        #[cfg(target_os = "linux")]
        let record_size = [0xba, 0xf8, 0, 0, 0]; // mov edx, 248
        #[cfg(windows)]
        let record_size = [0x41, 0xb8, 0xf8, 0, 0, 0]; // mov r8d, 248
        if !std::slice::from_raw_parts(update_code, 512)
            .windows(record_size.len())
            .any(|bytes| bytes == record_size)
        {
            return Err(Error::Unavailable);
        }
        if matches!(operation, "probe" | "probe_online") {
            // Startup probes for install/resume pass the target appid so we wait
            // for Steam to finish logging on and populating subscriptions rather
            // than racing cached local SteamID state during startup.
            if operation == "probe_online" && !logged_on {
                return Err(Error::Network);
            }
            if appid != 0 {
                if !logged_on {
                    return Err(Error::Network);
                }
                if !method::<unsafe extern "C" fn(Object, u32) -> bool>(apps, 6)(apps, appid) {
                    return Err(Error::NotOwned);
                }
            }
            return Ok(Status {
                state: 0,
                library: 0,
                download_total: None,
                downloaded: None,
            });
        }
        if appid == 0 {
            return Err(Error::Rejected);
        }
        let state = method::<unsafe extern "C" fn(Object, u32) -> u32>(manager, 4)(manager, appid);
        let folder =
            method::<unsafe extern "C" fn(Object, u32) -> u32>(manager, 82)(manager, appid);
        let folder = if folder == u32::MAX { 0 } else { folder };
        if operation == "status" {
            // AppUpdateInfo's current network stage counters (done/total) are at 0x80/0x88, verified
            // against the client proxy and a live download. Manifests are snapshots,
            // so they cannot supply live transfer progress.
            let mut update = [0u64; 31];
            let valid = method::<unsafe extern "C" fn(Object, u32, *mut u64) -> bool>(manager, 20)(
                manager,
                appid,
                update.as_mut_ptr(),
            );
            let valid = valid && update[16] <= update[17];
            return Ok(Status {
                state,
                library: folder,
                download_total: valid.then_some(update[17]),
                downloaded: valid.then_some(update[16]),
            });
        }
        if state & 8192 != 0 {
            return Err(Error::Running);
        }
        if matches!(operation, "claim" | "claim_install") {
            if !logged_on {
                return Err(Error::Network);
            }
            if !method::<unsafe extern "C" fn(Object, u32) -> bool>(apps, 6)(apps, appid) {
                const BILLING_REQUEST_FREE_SLOT: usize = 6;
                const BILLING_REQUEST_FREE_SIGS: [[u32; 2]; 1] = [[0xe288c3fc, 0xe41b68db]];
                let billing = method::<Get>(engine, 15)(
                    engine,
                    session.user,
                    session.pipe,
                    c"CLIENTBILLING_INTERFACE_VERSION001".as_ptr(),
                );
                if !identity(billing, b"17IClientBillingMap", b".?AVIClientBillingMap@@")
                    || !BILLING_REQUEST_FREE_SIGS
                        .into_iter()
                        .any(|ids| signature(billing, BILLING_REQUEST_FREE_SLOT, ids))
                {
                    return Err(Error::Unavailable);
                }
                let call = method::<unsafe extern "C" fn(Object, *const u32, u32) -> u64>(
                    billing,
                    BILLING_REQUEST_FREE_SLOT,
                )(billing, &appid, 1);
                if call == 0 {
                    return Err(Error::Rejected);
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
                let mut granted = false;
                while std::time::Instant::now() < deadline {
                    if method::<unsafe extern "C" fn(Object, u32) -> bool>(apps, 6)(apps, appid) {
                        granted = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
                if !granted {
                    return Err(Error::NotOwned);
                }
            }
            if operation == "claim" {
                return Ok(Status {
                    state: method::<unsafe extern "C" fn(Object, u32) -> u32>(manager, 4)(
                        manager, appid,
                    ),
                    library: folder,
                    download_total: None,
                    downloaded: None,
                });
            }
        }
        // Check logon before subscription: while Steam is offline or still signing
        // in with a cached SteamID, BIsSubscribedApp can return false for owned games.
        if matches!(operation, "install" | "resume") {
            if !logged_on {
                return Err(Error::Network);
            }
            if !method::<unsafe extern "C" fn(Object, u32) -> bool>(apps, 6)(apps, appid) {
                return Err(Error::NotOwned);
            }
        }
        if matches!(operation, "pause" | "resume") {
            // These are the placements used by Steam's own Downloads.PauseAppUpdate
            // (6) and ResumeAppUpdate (1) handlers. They affect this app only.
            if !method::<unsafe extern "C" fn(Object, u32, u32) -> bool>(manager, 56)(
                manager,
                appid,
                if operation == "pause" { 6 } else { 1 },
            ) {
                return Err(Error::Rejected);
            }
            return Ok(Status {
                state,
                library: folder,
                download_total: None,
                downloaded: None,
            });
        }
        let result = if matches!(operation, "install" | "claim_install") {
            if state & 4 != 0 && state & !(2 | 4 | 64) == 0 {
                return Ok(Status {
                    state,
                    library: folder,
                    download_total: None,
                    downloaded: None,
                });
            }
            // Keep partial installs in their existing library. New installs use the
            // main local library (0). Steam owns depot/Proton selection and scheduling.
            method::<unsafe extern "C" fn(Object, u32, u32, bool) -> u32>(manager, 0)(
                manager, appid, folder, false,
            )
        } else {
            if state & 1 != 0 {
                return Ok(Status {
                    state,
                    library: folder,
                    download_total: None,
                    downloaded: None,
                });
            }
            method::<unsafe extern "C" fn(Object, u32) -> u32>(manager, 1)(manager, appid)
        };
        if result != 0 {
            return Err(update_error(result));
        }
        Ok(Status {
            state: method::<unsafe extern "C" fn(Object, u32) -> u32>(manager, 4)(manager, appid),
            library: folder,
            download_total: None,
            downloaded: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_updates_block_play_until_the_committed_manifest_is_current() {
        let pending = manifest_progress(
            manifest(2 | 4, 0, 0, 100).get("AppState").unwrap(),
            Operation::Update,
        );
        assert_eq!(pending.phase, Phase::Available);
        assert!(pending.blocks_play());
        assert!(!pending.active());
        let transfer = manifest_progress(
            manifest(2 | 4 | 1048576, 0, 25, 100)
                .get("AppState")
                .unwrap(),
            Operation::Update,
        );
        assert_eq!(transfer.phase, Phase::Downloading);
        assert_eq!(transfer.percent, Some(25));
        let committed = manifest_progress(
            manifest(4, 0, 100, 100).get("AppState").unwrap(),
            Operation::Update,
        );
        assert_eq!(committed.phase, Phase::Complete);
        assert!(!committed.blocks_play());
    }

    fn manifest(flags: u32, result: u32, bytes: u64, total: u64) -> vdf::Value {
        vdf::parse(&format!(r#""AppState" {{ "appid" "42" "installdir" "Game" "StateFlags" "{flags}" "UpdateResult" "{result}" "BytesDownloaded" "{bytes}" "BytesToDownload" "{total}" }}"#)).unwrap()
    }

    #[test]
    fn steam_scheduled_updates_are_reported_as_available() {
        let value = vdf::parse(
            r#""AppState" { "StateFlags" "6" "UpdateResult" "0"
             "BytesToDownload" "1234567" "ScheduledAutoUpdate" "4102444800" }"#,
        )
        .unwrap();
        let progress = manifest_progress(value.get("AppState").unwrap(), Operation::Update);
        assert_eq!(progress.phase, Phase::Available);
        assert_eq!(progress.scheduled_at, Some(4102444800));
        assert!(progress.label().starts_with("Scheduled in "));
        assert!(progress.error.is_none());
        assert_eq!(schedule_label(54 * 60 + 1), "Scheduled in 55m");
        assert_eq!(schedule_label(14 * 3600 + 27 * 60), "Scheduled in 14h 27m");
    }

    #[test]
    fn download_completion_waits_for_commit_and_pauses_are_not_errors() {
        for (flags, result, expected) in [
            (2 | 1048576, 0, Phase::Downloading),
            (2 | 1048576 | 2097152, 0, Phase::Downloading),
            (2 | 4194304, 0, Phase::Installing),
            (4 | 4194304, 0, Phase::Installing),
            (4, 0, Phase::Complete),
            (2 | 512, 2, Phase::Paused),
            (2 | 1024, 4, Phase::Queued),
        ] {
            let value = manifest(flags, result, 100, 100);
            let progress = manifest_progress(value.get("AppState").unwrap(), Operation::Install);
            assert_eq!(progress.phase, expected);
            assert!(progress.error.is_none());
            assert_eq!(
                progress.percent,
                matches!(
                    expected,
                    Phase::Downloading | Phase::Installing | Phase::Paused
                )
                .then_some(100)
            );
        }
        let value = manifest(2 | 1048576, 0, 25, 100);
        assert_eq!(
            manifest_progress(value.get("AppState").unwrap(), Operation::Install).percent,
            Some(25)
        );
        for (result, error) in [(5, Error::NotOwned), (6, Error::Network), (11, Error::Disk)] {
            let value = manifest(2, result, 0, 100);
            let progress = manifest_progress(value.get("AppState").unwrap(), Operation::Install);
            assert_eq!(progress.phase, Phase::Failed);
            assert_eq!(progress.error, Some(error));
        }
    }

    #[test]
    fn missing_or_rewritten_manifests_never_claim_a_completed_install() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("steamapps")).unwrap();
        assert_eq!(
            progress(dir.path(), 42, Operation::Install).phase,
            Phase::Starting
        );
        assert_eq!(
            progress(dir.path(), 42, Operation::Uninstall).phase,
            Phase::Complete
        );
        let path = dir.path().join("steamapps/appmanifest_42.acf");
        fs::write(&path, "\"AppState\" {").unwrap();
        assert_eq!(
            progress(dir.path(), 42, Operation::Uninstall).phase,
            Phase::Removing
        );
        fs::write(
            &path,
            r#""AppState" { "appid" "42" "installdir" "Game" "StateFlags" "4" }"#,
        )
        .unwrap();
        assert_ne!(
            progress(dir.path(), 42, Operation::Install).phase,
            Phase::Complete
        );
        fs::create_dir_all(dir.path().join("steamapps/common/Game")).unwrap();
        assert_eq!(
            progress(dir.path(), 42, Operation::Install).phase,
            Phase::Complete
        );
        assert_eq!(
            progress(dir.path(), 42, Operation::Uninstall).phase,
            Phase::Removing
        );
        fs::remove_dir_all(dir.path().join("steamapps")).unwrap();
        assert_eq!(
            progress(dir.path(), 42, Operation::Uninstall).phase,
            Phase::Failed
        );
    }

    #[test]
    fn losing_the_selected_library_never_completes_a_removal() {
        let root = tempfile::tempdir().unwrap();
        let drive = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("steamapps")).unwrap();
        fs::create_dir(drive.path().join("steamapps")).unwrap();
        fs::write(
            root.path().join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "1" {{ "path" "{}" }} }}"#,
                drive.path().display()
            ),
        )
        .unwrap();
        assert_eq!(libraries(root.path())[1].1, drive.path());
        fs::remove_dir(drive.path().join("steamapps")).unwrap();
        assert_eq!(libraries(root.path())[1].1, drive.path());
        assert_eq!(
            progress_in_library(drive.path(), 42, Operation::Uninstall).phase,
            Phase::Failed
        );
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    #[test]
    fn native_control_checks_ownership_identity_running_state_and_releases_its_pipe() {
        verify_native_control(&[]);
        verify_native_control(&["-DFIXTURE_NEW_PROXY"]);
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    fn verify_native_control(compiler_flags: &[&str]) {
        use std::process::Command;
        let dir = tempfile::tempdir().unwrap();
        let path = if cfg!(windows) {
            dir.path().join("steamclient64.dll")
        } else {
            fs::create_dir(dir.path().join("linux64")).unwrap();
            dir.path().join("linux64/steamclient.so")
        };
        assert!(
            Command::new("cc")
                .args(compiler_flags)
                .args(["-shared", "-fPIC", "-o"])
                .arg(&path)
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/steamcontrol.c"))
                .status()
                .unwrap()
                .success()
        );
        unsafe {
            let library = libloading::Library::new(path).unwrap();
            let set_state: libloading::Symbol<unsafe extern "C" fn(u32)> =
                library.get(b"fixture_state\0").unwrap();
            let set_logged_on: libloading::Symbol<unsafe extern "C" fn(bool)> =
                library.get(b"fixture_logged_on\0").unwrap();
            let incompatible: libloading::Symbol<unsafe extern "C" fn()> =
                library.get(b"fixture_incompatible\0").unwrap();
            let mutations: libloading::Symbol<unsafe extern "C" fn() -> u32> =
                library.get(b"fixture_mutations\0").unwrap();
            assert!(request(dir.path(), 0, "probe").is_ok());
            assert!(request(dir.path(), 42, "probe").is_ok());
            assert_eq!(
                request(dir.path(), 43, "probe").unwrap_err(),
                Error::NotOwned
            );
            set_logged_on(false);
            assert!(request(dir.path(), 0, "probe").is_ok());
            assert_eq!(
                request(dir.path(), 0, "probe_online").unwrap_err(),
                Error::Network
            );
            assert_eq!(
                request(dir.path(), 730, "claim").unwrap_err(),
                Error::Network
            );
            assert_eq!(
                request(dir.path(), 42, "probe").unwrap_err(),
                Error::Network
            );
            assert_eq!(
                request(dir.path(), 43, "probe").unwrap_err(),
                Error::Network
            );
            assert_eq!(
                request(dir.path(), 43, "install").unwrap_err(),
                Error::Network
            );
            assert_eq!(
                request(dir.path(), 43, "resume").unwrap_err(),
                Error::Network
            );
            set_logged_on(true);
            assert_eq!(request(dir.path(), 42, "status").unwrap().state, 4);
            assert_eq!(mutations(), 0);
            assert_eq!(request(dir.path(), 42, "uninstall").unwrap().state, 1);
            assert_eq!(
                request(dir.path(), 43, "install").unwrap_err(),
                Error::NotOwned
            );
            assert_eq!(mutations(), 1);
            assert_eq!(request(dir.path(), 42, "install").unwrap().state, 4);
            assert_eq!(mutations(), 2);
            set_state(2 | 4);
            assert_eq!(
                request(dir.path(), 42, "resume")
                    .unwrap()
                    .progress(Operation::Update)
                    .phase,
                Phase::Available
            );
            assert_eq!(mutations(), 3);
            let live = request(dir.path(), 42, "status").unwrap();
            assert_eq!(live.downloaded, Some(450));
            assert_eq!(live.download_total, Some(1000));
            assert_eq!(live.progress(Operation::Install).percent, Some(45));
            assert_eq!(live.progress(Operation::Install).phase, Phase::Downloading);
            request(dir.path(), 42, "pause").unwrap();
            assert_eq!(
                request(dir.path(), 42, "status")
                    .unwrap()
                    .progress(Operation::Install)
                    .phase,
                Phase::Paused
            );
            request(dir.path(), 42, "resume").unwrap();
            assert_eq!(
                request(dir.path(), 42, "status")
                    .unwrap()
                    .progress(Operation::Install)
                    .phase,
                Phase::Downloading
            );
            assert_eq!(
                request(dir.path(), 43, "resume").unwrap_err(),
                Error::NotOwned
            );
            assert_eq!(mutations(), 5);
            assert!(request(dir.path(), 0, "probe_online").is_ok());
            assert_eq!(
                request(dir.path(), 999, "claim").unwrap_err(),
                Error::Rejected
            );
            assert!(request(dir.path(), 730, "claim").is_ok());
            assert!(request(dir.path(), 730, "probe").is_ok());
            assert_eq!(mutations(), 5);
            assert_eq!(request(dir.path(), 731, "claim_install").unwrap().state, 4);
            assert!(request(dir.path(), 731, "probe").is_ok());
            assert_eq!(mutations(), 6);
            set_state(4 | 8192);
            assert_eq!(
                request(dir.path(), 42, "uninstall").unwrap_err(),
                Error::Running
            );
            assert_eq!(mutations(), 6);
            incompatible();
            assert_eq!(
                request(dir.path(), 42, "uninstall").unwrap_err(),
                Error::Unavailable
            );
            assert_eq!(mutations(), 6);
            assert_eq!(
                request(dir.path(), 42, "unexpected").unwrap_err(),
                Error::Rejected
            );
        }
    }
}
