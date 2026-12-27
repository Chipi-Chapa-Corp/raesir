use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShaderSettings {
    pub enabled: bool,
    pub background_processing: bool,
    pub disk_usage_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShaderProcessing {
    pub enabled: bool,
    pub active: bool,
    pub appid: u32,
    pub completion: f32,
}

impl ShaderProcessing {
    pub fn percent(&self) -> u8 {
        completion_percent(self.completion)
    }
}

pub fn completion_percent(value: f32) -> u8 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let scaled = if value <= 1.0 { value * 100.0 } else { value };
    scaled.round().clamp(0.0, 100.0) as u8
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Error {
    NotRunning,
    NotReady,
    Unavailable(String),
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        match error {
            Error::NotRunning | Error::NotReady => {
                "Finish signing in to Steam, then retry.".into()
            }
            Error::Unavailable(message) => message,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    Status,
    SetEnabled(bool),
    SetBackgroundProcessing(bool),
    Process(u32),
    Poll,
    Skip(u32),
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Response {
    Settings(ShaderSettings),
    Processing(ShaderProcessing),
    Skipped,
}

pub fn status(root: &Path) -> Result<ShaderSettings, Error> {
    match call(root, Request::Status)? {
        Response::Settings(settings) => Ok(settings),
        _ => Err(Error::Unavailable("Unexpected Steam shader response".into())),
    }
}

pub fn set_enabled(root: &Path, enabled: bool) -> Result<ShaderSettings, Error> {
    match call(root, Request::SetEnabled(enabled))? {
        Response::Settings(settings) => Ok(settings),
        _ => Err(Error::Unavailable("Unexpected Steam shader response".into())),
    }
}

pub fn set_background_processing(root: &Path, enabled: bool) -> Result<ShaderSettings, Error> {
    match call(root, Request::SetBackgroundProcessing(enabled))? {
        Response::Settings(settings) => Ok(settings),
        _ => Err(Error::Unavailable("Unexpected Steam shader response".into())),
    }
}

pub fn process(root: &Path, appid: u32) -> Result<ShaderProcessing, Error> {
    match call(root, Request::Process(appid))? {
        Response::Processing(state) => Ok(state),
        _ => Err(Error::Unavailable("Unexpected Steam shader response".into())),
    }
}

pub fn poll(root: &Path) -> Result<ShaderProcessing, Error> {
    match call(root, Request::Poll)? {
        Response::Processing(state) => Ok(state),
        _ => Err(Error::Unavailable("Unexpected Steam shader response".into())),
    }
}

pub fn skip(root: &Path, appid: u32) -> Result<(), Error> {
    match call(root, Request::Skip(appid))? {
        Response::Skipped => Ok(()),
        _ => Err(Error::Unavailable("Unexpected Steam shader response".into())),
    }
}

fn call(root: &Path, request: Request) -> Result<Response, Error> {
    if std::env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some() {
        return Err(Error::Unavailable(
            "Steam IPC is disabled for isolated diagnostics".into(),
        ));
    }
    let unavailable = |e: std::io::Error| Error::Unavailable(e.to_string());
    let input = tempfile::NamedTempFile::new().map_err(unavailable)?;
    crate::storage::write_json(input.path(), &request).map_err(Error::Unavailable)?;
    let output = tempfile::NamedTempFile::new().map_err(unavailable)?;
    let mut command = Command::new(std::env::current_exe().map_err(unavailable)?);
    command
        .arg("--steam-shader")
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
    let mut child = command.spawn().map_err(|e| {
        Error::Unavailable(format!("Could not start the Steam shader helper: {e}"))
    })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => {
                return Err(Error::Unavailable(
                    "Steam's shader helper exited unexpectedly".into(),
                ));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Unavailable(
                    "Steam's shader helper stopped responding".into(),
                ));
            }
        }
    }
    let bytes = fs::read(output.path()).map_err(unavailable)?;
    serde_json::from_slice::<Result<Response, Error>>(&bytes)
        .map_err(|_| Error::Unavailable("Steam's shader helper returned no result".into()))?
}

pub fn helper(root: &Path, input: &Path, output: &Path) {
    let result = (|| {
        let bytes = fs::read(input).map_err(|e| Error::Unavailable(e.to_string()))?;
        let request: Request =
            serde_json::from_slice(&bytes).map_err(|e| Error::Unavailable(e.to_string()))?;
        if !matches!(request, Request::Status | Request::Poll)
            && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some()
        {
            return Err(Error::Unavailable(
                "Steam shader actions are disabled in this diagnostic profile".into(),
            ));
        }
        request_impl(root, request)
    })();
    let _ = crate::storage::write_json(output, &result);
}

#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
fn request_impl(_: &Path, _: Request) -> Result<Response, Error> {
    Err(Error::Unavailable(
        "Steam's shader interface is not available on this platform".into(),
    ))
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn request_impl(root: &Path, request: Request) -> Result<Response, Error> {
    use crate::steam_ipc::proxy::{self, ModuleMap, Object, method};
    use std::ffi::c_char;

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
        type GetEngineInterface = unsafe extern "C" fn(Object, i32, i32) -> Object;
        let shader = method::<GetEngineInterface>(engine, 70)(engine, session.user, session.pipe);
        let unavailable = || Error::Unavailable("Steam's shader interface changed".into());
        if !proxy::identity(shader, b"16IClientShaderMap", b".?AVIClientShaderMap@@") {
            return Err(unavailable());
        }
        let map = ModuleMap::for_object(shader).ok_or_else(unavailable)?;
        let find = |name: &[u8], hint: usize| {
            proxy::find_verified_slot(shader, &map, b"IClientShader", name, hint, 40)
        };
        let is_enabled_slot =
            find(b"BIsShaderManagementEnabled", 0).ok_or_else(unavailable)?;
        let is_bg_slot =
            find(b"BIsShaderBackgroundProcessingEnabled", 1).ok_or_else(unavailable)?;
        let disk_usage_slot =
            find(b"GetShaderDepotsTotalDiskUsage", 4).ok_or_else(unavailable)?;

        let read_settings = || ShaderSettings {
            enabled: method::<unsafe extern "C" fn(Object) -> bool>(shader, is_enabled_slot)(shader),
            background_processing: method::<unsafe extern "C" fn(Object) -> bool>(
                shader, is_bg_slot,
            )(shader),
            disk_usage_bytes: method::<unsafe extern "C" fn(Object) -> u64>(
                shader,
                disk_usage_slot,
            )(shader),
        };

        match request {
            Request::Status => Ok(Response::Settings(read_settings())),
            Request::SetEnabled(enabled) => {
                let slot = find(b"EnableShaderManagement", 2).ok_or_else(unavailable)?;
                method::<unsafe extern "C" fn(Object, bool)>(shader, slot)(shader, enabled);
                Ok(Response::Settings(read_settings()))
            }
            Request::SetBackgroundProcessing(enabled) => {
                let slot =
                    find(b"EnableShaderBackgroundProcessing", 3).ok_or_else(unavailable)?;
                method::<unsafe extern "C" fn(Object, bool)>(shader, slot)(shader, enabled);
                Ok(Response::Settings(read_settings()))
            }
            Request::Process(appid) => {
                let enabled =
                    method::<unsafe extern "C" fn(Object) -> bool>(shader, is_enabled_slot)(shader);
                if !enabled || appid == 0 {
                    return Ok(Response::Processing(ShaderProcessing {
                        enabled,
                        active: false,
                        appid: 0,
                        completion: 0.0,
                    }));
                }
                let process_slot = find(b"ProcessShaderCache", 10).ok_or_else(unavailable)?;
                let completion_slot =
                    find(b"GetShaderCacheProcessingCompletion", 11).ok_or_else(unavailable)?;
                let app_slot =
                    find(b"GetShaderCacheProcessingAppID", 12).ok_or_else(unavailable)?;
                let started = method::<unsafe extern "C" fn(Object, u32) -> bool>(
                    shader,
                    process_slot,
                )(shader, appid);
                let active_app =
                    method::<unsafe extern "C" fn(Object) -> u32>(shader, app_slot)(shader);
                let completion =
                    method::<unsafe extern "C" fn(Object) -> f32>(shader, completion_slot)(shader);
                let active = started || active_app == appid;
                let reported_app = if active_app != 0 {
                    active_app
                } else if started {
                    appid
                } else {
                    0
                };
                Ok(Response::Processing(ShaderProcessing {
                    enabled,
                    active,
                    appid: reported_app,
                    completion: if completion.is_finite() {
                        completion
                    } else {
                        0.0
                    },
                }))
            }
            Request::Poll => {
                let enabled =
                    method::<unsafe extern "C" fn(Object) -> bool>(shader, is_enabled_slot)(shader);
                let completion_slot =
                    find(b"GetShaderCacheProcessingCompletion", 11).ok_or_else(unavailable)?;
                let app_slot =
                    find(b"GetShaderCacheProcessingAppID", 12).ok_or_else(unavailable)?;
                let active_app =
                    method::<unsafe extern "C" fn(Object) -> u32>(shader, app_slot)(shader);
                let completion =
                    method::<unsafe extern "C" fn(Object) -> f32>(shader, completion_slot)(shader);
                Ok(Response::Processing(ShaderProcessing {
                    enabled,
                    active: active_app != 0,
                    appid: active_app,
                    completion: if completion.is_finite() {
                        completion
                    } else {
                        0.0
                    },
                }))
            }
            Request::Skip(appid) => {
                let slot = find(b"SkipShaderProcessing", 13).ok_or_else(unavailable)?;
                method::<unsafe extern "C" fn(Object, u32)>(shader, slot)(shader, appid);
                Ok(Response::Skipped)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_percent_handles_unit_and_percentage_scales() {
        assert_eq!(completion_percent(0.0), 0);
        assert_eq!(completion_percent(-0.5), 0);
        assert_eq!(completion_percent(f32::NAN), 0);
        assert_eq!(completion_percent(0.674), 67);
        assert_eq!(completion_percent(1.0), 100);
        assert_eq!(completion_percent(67.4), 67);
        assert_eq!(completion_percent(150.0), 100);
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    #[test]
    fn native_shader_ipc_reads_toggles_processes_and_skips_across_shifted_slots() {
        verify_shader_fixture(&[]);
        verify_shader_fixture(&["-DFIXTURE_SHIFTED_SLOTS"]);
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    fn verify_shader_fixture(compiler_flags: &[&str]) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("shader_fixture.c");
        let library = if cfg!(windows) {
            dir.path().join("steamclient64.dll")
        } else {
            fs::create_dir_all(dir.path().join("linux64")).unwrap();
            dir.path().join("linux64/steamclient.so")
        };
        fs::write(
            &source,
            r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef struct { void **vtable; } Object;
static Object client, engine, user, shader;
static void *client_table[20], *engine_table[72], *user_table[3], *shader_table[32];
#ifdef _WIN32
struct RttiInfo {
    void *type_vtable, *spare;
    char name[32];
    uint32_t locator[6];
};
static struct RttiInfo shader_info = {
    .name = ".?AVIClientShaderMap@@",
    .locator = {1, 0, 0, 0, 0, offsetof(struct RttiInfo, locator)},
};
#define SHADER_RTTI shader_info.locator
#else
static struct { void *unused; const char *name; } shader_info = {0, "16IClientShaderMap"};
#define SHADER_RTTI &shader_info
#endif

static const char *volatile sink_str = 0;
#define TAG_METHOD(iface, name) do { sink_str = iface; sink_str = name; } while (0)

static bool f_enabled = true;
static bool f_bg = false;
static uint64_t f_disk = 123456789ULL;
static uint32_t f_proc_app = 0;
static float f_completion = 0.0f;
static uint32_t f_skipped = 0;

static int create_pipe(void *self) { (void)self; return 7; }
static bool release_pipe(void *self, int pipe) { (void)self; return pipe == 7; }
static int connect_user(void *self, int pipe) { (void)self; return pipe == 7 ? 8 : 0; }
static void release_user(void *self, int pipe, int h) { (void)self; (void)pipe; (void)h; }
static void *get_user(void *self, int h, int p, const char *v) {
    (void)self; (void)h; (void)p;
    return strcmp(v, "SteamUser019") == 0 ? &user : 0;
}
static bool logged_on(void *self) { (void)self; return true; }
#ifdef _WIN32
static uint64_t *steam_id(void *self, uint64_t *out) { (void)self; *out = 76561198000000000ULL; return out; }
#else
static uint64_t steam_id(void *self) { (void)self; return 76561198000000000ULL; }
#endif
static void *get_shader(void *self, int h, int p) {
    (void)self;
    return (h == 8 && p == 7) ? &shader : 0;
}

static bool sh_is_enabled(void *self) { (void)self; TAG_METHOD("IClientShader", "BIsShaderManagementEnabled"); return f_enabled; }
static bool sh_is_bg(void *self) { (void)self; TAG_METHOD("IClientShader", "BIsShaderBackgroundProcessingEnabled"); return f_bg; }
static void sh_set_enabled(void *self, bool v) { (void)self; TAG_METHOD("IClientShader", "EnableShaderManagement"); f_enabled = v; }
static void sh_set_bg(void *self, bool v) { (void)self; TAG_METHOD("IClientShader", "EnableShaderBackgroundProcessing"); f_bg = v; }
static uint64_t sh_disk_usage(void *self) { (void)self; TAG_METHOD("IClientShader", "GetShaderDepotsTotalDiskUsage"); return f_disk; }
static bool sh_process(void *self, uint32_t appid) {
    (void)self;
    TAG_METHOD("IClientShader", "ProcessShaderCache");
    if (!f_enabled || appid == 999) return false;
    f_proc_app = appid;
    f_completion = 0.42f;
    return true;
}
static float sh_completion(void *self) { (void)self; TAG_METHOD("IClientShader", "GetShaderCacheProcessingCompletion"); return f_completion; }
static uint32_t sh_proc_app(void *self) { (void)self; TAG_METHOD("IClientShader", "GetShaderCacheProcessingAppID"); return f_proc_app; }
static void sh_skip(void *self, uint32_t appid) {
    (void)self;
    TAG_METHOD("IClientShader", "SkipShaderProcessing");
    f_skipped = appid;
    if (f_proc_app == appid) { f_proc_app = 0; f_completion = 0.0f; }
}

void fixture_set_completion(float value) { f_completion = value; }
void fixture_incompatible(void) {
#ifdef _WIN32
    shader_info.name[0] = '!';
#else
    shader_info.name = "17ChangedShaderMap";
#endif
}
uint32_t fixture_skipped(void) { return f_skipped; }

void *CreateInterface(const char *version, int *result) {
    (void)result;
    client_table[0] = create_pipe; client_table[1] = release_pipe;
    client_table[2] = connect_user; client_table[4] = release_user;
    client_table[5] = get_user;
    user_table[1] = logged_on; user_table[2] = steam_id;
    engine_table[70] = get_shader;
    shader_table[0] = SHADER_RTTI;
#ifdef FIXTURE_SHIFTED_SLOTS
    shader_table[2] = sh_is_enabled;
    shader_table[3] = sh_is_bg;
    shader_table[4] = sh_set_enabled;
    shader_table[5] = sh_set_bg;
    shader_table[6] = sh_disk_usage;
    shader_table[13] = sh_process;
    shader_table[14] = sh_completion;
    shader_table[15] = sh_proc_app;
    shader_table[16] = sh_skip;
#else
    shader_table[1] = sh_is_enabled;
    shader_table[2] = sh_is_bg;
    shader_table[3] = sh_set_enabled;
    shader_table[4] = sh_set_bg;
    shader_table[5] = sh_disk_usage;
    shader_table[11] = sh_process;
    shader_table[12] = sh_completion;
    shader_table[13] = sh_proc_app;
    shader_table[14] = sh_skip;
#endif
    client.vtable = client_table;
    engine.vtable = engine_table;
    user.vtable = user_table;
    shader.vtable = &shader_table[1];
    if (strcmp(version, "SteamClient017") == 0) return &client;
    if (strcmp(version, "CLIENTENGINE_INTERFACE_VERSION005") == 0) return &engine;
    return 0;
}
"#,
        )
        .unwrap();
        let status = Command::new("cc")
            .args(compiler_flags)
            .args(["-shared", "-fPIC", "-o"])
            .arg(&library)
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());

        let lib = unsafe { libloading::Library::new(&library).unwrap() };
        let set_completion: libloading::Symbol<unsafe extern "C" fn(f32)> =
            unsafe { lib.get(b"fixture_set_completion\0").unwrap() };
        let incompatible: libloading::Symbol<unsafe extern "C" fn()> =
            unsafe { lib.get(b"fixture_incompatible\0").unwrap() };
        let skipped: libloading::Symbol<unsafe extern "C" fn() -> u32> =
            unsafe { lib.get(b"fixture_skipped\0").unwrap() };

        assert_eq!(
            request_impl(dir.path(), Request::Status),
            Ok(Response::Settings(ShaderSettings {
                enabled: true,
                background_processing: false,
                disk_usage_bytes: 123_456_789,
            }))
        );
        assert_eq!(
            request_impl(dir.path(), Request::SetBackgroundProcessing(true)),
            Ok(Response::Settings(ShaderSettings {
                enabled: true,
                background_processing: true,
                disk_usage_bytes: 123_456_789,
            }))
        );
        let proc_state = request_impl(dir.path(), Request::Process(2445260)).unwrap();
        assert_eq!(
            proc_state,
            Response::Processing(ShaderProcessing {
                enabled: true,
                active: true,
                appid: 2445260,
                completion: 0.42,
            })
        );
        unsafe { set_completion(0.85) };
        let polled = request_impl(dir.path(), Request::Poll).unwrap();
        assert_eq!(
            polled,
            Response::Processing(ShaderProcessing {
                enabled: true,
                active: true,
                appid: 2445260,
                completion: 0.85,
            })
        );
        assert_eq!(
            request_impl(dir.path(), Request::Skip(2445260)),
            Ok(Response::Skipped)
        );
        assert_eq!(unsafe { skipped() }, 2445260);
        assert_eq!(
            request_impl(dir.path(), Request::Poll),
            Ok(Response::Processing(ShaderProcessing {
                enabled: true,
                active: false,
                appid: 0,
                completion: 0.0,
            }))
        );
        assert_eq!(
            request_impl(dir.path(), Request::SetEnabled(false)),
            Ok(Response::Settings(ShaderSettings {
                enabled: false,
                background_processing: true,
                disk_usage_bytes: 123_456_789,
            }))
        );
        assert_eq!(
            request_impl(dir.path(), Request::Process(2445260)),
            Ok(Response::Processing(ShaderProcessing {
                enabled: false,
                active: false,
                appid: 0,
                completion: 0.0,
            }))
        );
        unsafe { incompatible() };
        assert!(matches!(
            request_impl(dir.path(), Request::Status),
            Err(Error::Unavailable(_))
        ));
    }
}
