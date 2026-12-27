//! Experimental read-only client IPC. Called only in a disposable helper process.
//! The client ABI is versioned but not a general-purpose launcher API contract.
use crate::model::{OwnedGame, OwnedLibrary};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const APPINFO_V42_MAGIC: u32 = 0x0756442a;
const APPINFO_V42_HEADER_LEN: usize = 44;
const MAX_APPINFO_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SHARD_TOTAL_BYTES: usize = 128 * 1024 * 1024;

enum BinValue<'a> {
    Str(Cow<'a, str>),
    Int32(i32),
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or("Truncated Steam appinfo cache")?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn walk_bin_vdf<'a>(
    buf: &'a [u8],
    pos: &mut usize,
    strings: &[&'a str],
    path: &mut Vec<&'a str>,
    depth: usize,
    on_leaf: &mut impl FnMut(&[&'a str], &'a str, BinValue<'a>),
) -> Result<(), String> {
    if depth > 32 {
        return Err("Steam appinfo cache nesting too deep".into());
    }
    while *pos < buf.len() {
        let tag = buf[*pos];
        *pos += 1;
        if tag == 0x08 {
            return Ok(());
        }
        let key_idx = read_u32_le(buf, *pos)? as usize;
        *pos += 4;
        let key = *strings
            .get(key_idx)
            .ok_or("Invalid key index in Steam appinfo cache")?;
        match tag {
            0x00 => {
                path.push(key);
                walk_bin_vdf(buf, pos, strings, path, depth + 1, on_leaf)?;
                path.pop();
            }
            0x01 => {
                let rel = buf[*pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or("Unterminated string in Steam appinfo cache")?;
                let val = String::from_utf8_lossy(&buf[*pos..*pos + rel]);
                *pos += rel + 1;
                on_leaf(path, key, BinValue::Str(val));
            }
            0x02 => {
                let val = read_u32_le(buf, *pos)? as i32;
                *pos += 4;
                on_leaf(path, key, BinValue::Int32(val));
            }
            0x03 | 0x04 | 0x06 => {
                if *pos + 4 > buf.len() {
                    return Err("Truncated value in Steam appinfo cache".into());
                }
                *pos += 4;
            }
            0x05 => {
                let mut found = false;
                while *pos + 2 <= buf.len() {
                    let is_nul = buf[*pos] == 0 && buf[*pos + 1] == 0;
                    *pos += 2;
                    if is_nul {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Err("Unterminated wide string in Steam appinfo cache".into());
                }
            }
            0x07 | 0x0a => {
                if *pos + 8 > buf.len() {
                    return Err("Truncated 64-bit value in Steam appinfo cache".into());
                }
                *pos += 8;
            }
            _ => {
                return Err(format!(
                    "Unsupported tag {tag:#x} in Steam appinfo cache"
                ));
            }
        }
    }
    Ok(())
}

fn parse_v42_shard(
    bytes: &[u8],
    mut on_app: impl FnMut(u32, &[u8], &[&str]) -> Result<(), String>,
) -> Result<(), String> {
    if bytes.len() < APPINFO_V42_HEADER_LEN {
        return Err("Truncated Steam appinfo v42 header".into());
    }
    let magic = read_u32_le(bytes, 0)?;
    if magic != APPINFO_V42_MAGIC {
        return Err("Unexpected Steam appinfo shard magic".into());
    }
    let app_count = read_u32_le(bytes, 16)? as usize;
    let entries_len = read_u32_le(bytes, 20)? as usize;
    let str_count = read_u32_le(bytes, 24)? as usize;
    let str_len = read_u32_le(bytes, 28)? as usize;
    let kv_len = read_u32_le(bytes, 32)? as usize;

    let str_start = APPINFO_V42_HEADER_LEN
        .checked_add(entries_len)
        .ok_or("Overflow in Steam appinfo header")?;
    let kv_start = str_start
        .checked_add(str_len)
        .ok_or("Overflow in Steam appinfo header")?;
    let end = kv_start
        .checked_add(kv_len)
        .ok_or("Overflow in Steam appinfo header")?;
    if end > bytes.len() {
        return Err("Truncated Steam appinfo v42 shard".into());
    }
    if app_count == 0 {
        return Ok(());
    }
    if entries_len % app_count != 0 {
        return Err("Invalid entry table size in Steam appinfo shard".into());
    }
    let entry_size = entries_len / app_count;
    if entry_size < 12 {
        return Err("Invalid entry stride in Steam appinfo shard".into());
    }

    let mut strings = Vec::with_capacity(str_count);
    let mut pos = str_start;
    for _ in 0..str_count {
        let rel = bytes[pos..kv_start]
            .iter()
            .position(|&b| b == 0)
            .ok_or("Truncated string table in Steam appinfo shard")?;
        let text = std::str::from_utf8(&bytes[pos..pos + rel])
            .map_err(|_| "Invalid UTF-8 in Steam appinfo string table")?;
        strings.push(text);
        pos += rel + 1;
    }

    for i in 0..app_count {
        let base = APPINFO_V42_HEADER_LEN + i * entry_size;
        let appid = read_u32_le(bytes, base)?;
        let kv_off = read_u32_le(bytes, base + 4)? as usize;
        let kv_size = read_u32_le(bytes, base + 8)? as usize;
        if kv_size <= 20 {
            continue;
        }
        let record_start = kv_start
            .checked_add(kv_off)
            .ok_or("Overflow in Steam appinfo record offset")?;
        let record_end = record_start
            .checked_add(kv_size)
            .ok_or("Overflow in Steam appinfo record length")?;
        if record_end > end {
            return Err("Out-of-bounds record in Steam appinfo shard".into());
        }
        on_app(appid, &bytes[record_start + 20..record_end], &strings)?;
    }
    Ok(())
}

fn collect_games_from_v42_shard(bytes: &[u8], games: &mut Vec<OwnedGame>) -> Result<(), String> {
    parse_v42_shard(bytes, |appid, kv, strings| {
        let mut name: Option<String> = None;
        let mut kind: Option<String> = None;
        let mut pos = 0usize;
        let mut path = Vec::with_capacity(8);
        walk_bin_vdf(kv, &mut pos, strings, &mut path, 0, &mut |path, key, val| {
            let in_common = matches!(path, ["appinfo", "common"] | ["common"]);
            if !in_common {
                return;
            }
            if let BinValue::Str(text) = val {
                if key == "name" {
                    name = Some(text.into_owned());
                } else if key == "type" {
                    kind = Some(text.into_owned());
                }
            }
        })?;
        let Some(title) = name else {
            return Ok(());
        };
        let kind = kind.unwrap_or_default();
        if !["game", "demo", "mod"]
            .iter()
            .any(|k| kind.eq_ignore_ascii_case(k))
        {
            return Ok(());
        }
        games.push(OwnedGame {
            appid,
            name: title,
            is_demo: kind.eq_ignore_ascii_case("demo"),
        });
        Ok(())
    })
}

fn v42_shard_paths(dir: &Path) -> Option<Vec<PathBuf>> {
    let entries = fs::read_dir(dir).ok()?;
    let mut shards: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("appinfo_") && n.ends_with(".vdf"))
        })
        .collect();
    if shards.is_empty() {
        return None;
    }
    shards.sort();
    Some(shards)
}

fn catalog_from_v42_shards(shards: &[PathBuf]) -> Result<Vec<OwnedGame>, String> {
    let mut games = Vec::new();
    let mut total_bytes = 0usize;
    let mut parsed_any = false;
    for shard in shards {
        let file = fs::File::open(shard).map_err(|_| "Cannot read Steam's appinfo cache")?;
        let bytes = crate::util::read_limited(file, MAX_APPINFO_BYTES)
            .map_err(|_| "Cannot read Steam's appinfo cache")?
            .ok_or("Steam appinfo cache is too large")?;
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_SHARD_TOTAL_BYTES {
            return Err("Steam appinfo cache is too large".into());
        }
        collect_games_from_v42_shard(&bytes, &mut games).map_err(|_| {
            "Cannot parse Steam's appinfo cache; wait for Steam to finish loading its library and retry"
        })?;
        parsed_any = true;
    }
    if !parsed_any || games.is_empty() {
        return Err(
            "Steam's catalog has no game metadata yet. Open the Steam library and retry.".into(),
        );
    }
    Ok(games)
}

pub fn catalog_for_root(root: &Path) -> Result<Vec<OwnedGame>, String> {
    let shard_dir = root.join("appcache/appinfo");
    if let Some(shards) = v42_shard_paths(&shard_dir) {
        return catalog_from_v42_shards(&shards);
    }
    catalog(&root.join("appcache/appinfo.vdf"))
}

pub fn catalog(path: &Path) -> Result<Vec<OwnedGame>, String> {
    if path.is_dir() {
        let shards =
            v42_shard_paths(path).ok_or("Steam's appinfo cache is not available yet")?;
        return catalog_from_v42_shards(&shards);
    }
    let file = fs::File::open(path).map_err(|_| "Steam's appinfo cache is not available yet")?;
    let mut bytes = crate::util::read_limited(file, MAX_APPINFO_BYTES)
        .map_err(|_| "Cannot read Steam's appinfo cache")?
        .ok_or("Steam appinfo cache is too large")?;
    if bytes.len() >= 4 && read_u32_le(&bytes, 0).ok() == Some(APPINFO_V42_MAGIC) {
        let mut games = Vec::new();
        collect_games_from_v42_shard(&bytes, &mut games).map_err(|_| {
            "Cannot parse Steam's appinfo cache; wait for Steam to finish loading its library and retry"
        })?;
        if games.is_empty() {
            return Err(
                "Steam's catalog has no game metadata yet. Open the Steam library and retry."
                    .into(),
            );
        }
        return Ok(games);
    }
    // The parser expects an entry-sized lookahead even at the four-byte EOF
    // marker. Padding our private snapshot handles short catalogs/v40 safely.
    bytes.resize(bytes.len() + 68, 0);
    let parsed = steam_vdf_parser::parse_appinfo(&bytes).map_err(|_| "Cannot parse Steam's appinfo cache; wait for Steam to finish loading its library and retry")?;
    let apps = parsed
        .as_obj()
        .ok_or("Steam appinfo cache has no app records")?;
    let mut games = Vec::new();
    for (id, app) in apps.iter() {
        let Ok(appid) = id.parse::<u32>() else {
            continue;
        };
        let app = app.get("appinfo").unwrap_or(app);
        let Some(title) = app.get_str(&["common", "name"]) else {
            continue;
        };
        let kind = app.get_str(&["common", "type"]).unwrap_or("");
        if !["game", "demo", "mod"]
            .iter()
            .any(|k| kind.eq_ignore_ascii_case(k))
        {
            continue;
        }
        games.push(OwnedGame {
            appid,
            name: title.into(),
            is_demo: kind.eq_ignore_ascii_case("demo"),
        });
    }
    if games.is_empty() {
        return Err(
            "Steam's catalog has no game metadata yet. Open the Steam library and retry.".into(),
        );
    }
    Ok(games)
}

pub(crate) fn official_tool_id(apps: &steam_vdf_parser::Obj<'_>, name: &str) -> Option<u32> {
    let entries = apps
        .iter()
        .filter_map(|(_, value)| {
            value
                .get("appinfo")
                .unwrap_or(value)
                .get("extended")?
                .get("compat_tools")?
                .as_obj()
        })
        .flat_map(|tools| tools.iter())
        .collect::<Vec<_>>();
    if let Some((_, entry)) = entries.iter().find(|(key, _)| key.as_ref() == name) {
        return entry.get_str(&["appid"])?.parse().ok();
    }
    let ids = entries
        .iter()
        .filter(|(_, tool)| {
            tool.get_str(&["aliases"])
                .is_some_and(|s| s.split(',').any(|alias| alias.trim() == name))
        })
        .filter_map(|(_, tool)| tool.get_str(&["appid"])?.parse::<u32>().ok())
        .collect::<HashSet<_>>();
    (ids.len() == 1).then(|| *ids.iter().next().unwrap())
}

pub(crate) fn compat_tool_appid(root: &Path, name: &str) -> Option<u32> {
    let shard_dir = root.join("appcache/appinfo");
    if let Some(shards) = v42_shard_paths(&shard_dir) {
        let mut tools: HashMap<String, (Option<u32>, Vec<String>)> = HashMap::new();
        let mut total_bytes = 0usize;
        for shard in shards {
            let Ok(file) = fs::File::open(shard) else {
                continue;
            };
            let Ok(Some(bytes)) = crate::util::read_limited(file, MAX_APPINFO_BYTES) else {
                continue;
            };
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > MAX_SHARD_TOTAL_BYTES {
                break;
            }
            let _ = parse_v42_shard(&bytes, |_appid, kv, strings| {
                let mut pos = 0usize;
                let mut path = Vec::with_capacity(8);
                walk_bin_vdf(kv, &mut pos, strings, &mut path, 0, &mut |path, key, val| {
                    let tool_name = match path {
                        ["appinfo", "extended", "compat_tools", tool]
                        | ["extended", "compat_tools", tool] => *tool,
                        _ => return,
                    };
                    let entry = tools.entry(tool_name.to_owned()).or_default();
                    if key == "appid" {
                        match val {
                            BinValue::Int32(id) if id > 0 => entry.0 = Some(id as u32),
                            BinValue::Str(s) => {
                                if let Ok(id) = s.parse::<u32>() {
                                    entry.0 = Some(id);
                                }
                            }
                            _ => {}
                        }
                    } else if key == "aliases"
                        && let BinValue::Str(s) = val
                    {
                        entry.1 = s.split(',').map(|a| a.trim().to_owned()).collect();
                    }
                })
            });
        }
        if let Some((Some(id), _)) = tools.get(name) {
            return Some(*id);
        }
        let ids: HashSet<u32> = tools
            .values()
            .filter(|(_, aliases)| aliases.iter().any(|a| a == name))
            .filter_map(|(id, _)| *id)
            .collect();
        return (ids.len() == 1).then(|| *ids.iter().next().unwrap());
    }

    let file = fs::File::open(root.join("appcache/appinfo.vdf")).ok()?;
    let mut bytes = crate::util::read_limited(file, MAX_APPINFO_BYTES).ok()??;
    bytes.resize(bytes.len() + 68, 0);
    let parsed = steam_vdf_parser::parse_appinfo(&bytes).ok()?;
    official_tool_id(parsed.as_obj()?, name)
}

pub const fn supported() -> bool {
    cfg!(all(
        any(target_os = "linux", target_os = "windows"),
        target_arch = "x86_64"
    ))
}

#[cfg(any(target_os = "windows", test))]
fn windows_library_path(path: &Path) -> std::path::PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    let normalized = if let Some(unc) = text
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| text.strip_prefix(r"\\?\unc\"))
    {
        format!(r"\\{unc}")
    } else if let Some(local) = text.strip_prefix(r"\\?\") {
        local.to_owned()
    } else {
        text.to_owned()
    };
    std::path::PathBuf::from(normalized.replace('/', r"\"))
}

#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    target_arch = "x86_64"
))]
pub(crate) fn client_library(root: &Path) -> Result<libloading::Library, String> {
    #[cfg(target_os = "linux")]
    unsafe {
        libloading::Library::new(root.join("linux64/steamclient.so"))
            .map_err(|_| "Cannot load the installed Steam client library in this runtime".into())
    }
    #[cfg(target_os = "windows")]
    {
        // Resolve dependencies beside this exact client DLL. Do not change the
        // process-wide DLL search directory or load a 32-bit Steam client.
        // LoadLibraryExW with LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR rejects \\?\ paths.
        let path = crate::steam_control::client_library_path(root)
            .ok_or("Cannot find the installed 64-bit Steam client library")?;
        let path = windows_library_path(&path);
        unsafe {
            libloading::os::windows::Library::load_with_flags(path, 0x00000100 | 0x00001000)
                .map(Into::into)
                .map_err(|_| "Cannot load Steam's 64-bit client and its dependencies".into())
        }
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    target_arch = "x86_64"
))]
pub fn probe(root: &Path) -> Result<OwnedLibrary, String> {
    use std::ffi::{c_char, c_void};
    type Obj = *mut c_void;
    type Create = unsafe extern "C" fn(*const c_char, *mut i32) -> Obj;
    type NewPipe = unsafe extern "C" fn(Obj) -> i32;
    type Connect = unsafe extern "C" fn(Obj, i32) -> i32;
    type GetInterface = unsafe extern "C" fn(Obj, i32, i32, *const c_char) -> Obj;
    type ReleaseUser = unsafe extern "C" fn(Obj, i32, i32);
    type ReleasePipe = unsafe extern "C" fn(Obj, i32) -> bool;
    type LoggedOn = unsafe extern "C" fn(Obj) -> bool;
    type Subscribed = unsafe extern "C" fn(Obj, u32) -> bool;
    // Exact vtable slots of SteamClient017, SteamUser019 and STEAMAPPS_INTERFACE_VERSION008.
    // Safety: only pointers from the matching versioned CreateInterface/GetISteam*
    // factories may be passed here, and the Library stays loaded for their lifetime.
    unsafe fn method<T: Copy>(object: Obj, slot: usize) -> T {
        unsafe {
            let table = *(object as *const *const *const c_void);
            std::mem::transmute_copy(&*table.add(slot))
        }
    }
    unsafe fn steam_id(user: Obj) -> u64 {
        #[cfg(target_os = "linux")]
        {
            unsafe { method::<unsafe extern "C" fn(Obj) -> u64>(user, 2)(user) }
        }
        #[cfg(target_os = "windows")]
        {
            // CSteamID is a non-POD C++ class. MSVC x64 returns it in a caller
            // buffer (this=RCX, result=RDX), unlike Linux's scalar RAX return.
            // Valve's ISteamUser::GetSteamID declaration and MS x64 return ABI.
            let mut id = 0u64;
            unsafe {
                method::<unsafe extern "C" fn(Obj, *mut u64) -> *mut u64>(user, 2)(user, &mut id);
            }
            id
        }
    }
    struct Session {
        client: Obj,
        pipe: i32,
        user: i32,
    }
    impl Drop for Session {
        fn drop(&mut self) {
            unsafe {
                if self.user != 0 {
                    method::<ReleaseUser>(self.client, 4)(self.client, self.pipe, self.user);
                }
                if self.pipe != 0 {
                    method::<ReleasePipe>(self.client, 1)(self.client, self.pipe);
                }
            }
        }
    }
    let candidates = catalog_for_root(root)?;
    // No credentials/tokens are read, copied, or passed to the helper.
    unsafe {
        let library = client_library(root)?;
        let create: libloading::Symbol<Create> = library
            .get(b"CreateInterface\0")
            .map_err(|_| "Steam client factory is unavailable")?;
        let client = create(c"SteamClient017".as_ptr(), std::ptr::null_mut());
        if client.is_null() {
            return Err("SteamClient017 is not supported by this client build".into());
        }
        let mut session = Session {
            client,
            pipe: method::<NewPipe>(client, 0)(client),
            user: 0,
        };
        if session.pipe == 0 {
            return Err("Steam is not ready for client IPC. Finish signing in and retry.".into());
        }
        session.user = method::<Connect>(client, 2)(client, session.pipe);
        if session.user == 0 {
            return Err("Steam has no logged-in global user. Finish signing in and retry.".into());
        }
        let user = method::<GetInterface>(client, 5)(
            client,
            session.user,
            session.pipe,
            c"SteamUser019".as_ptr(),
        );
        let apps = method::<GetInterface>(client, 15)(
            client,
            session.user,
            session.pipe,
            c"STEAMAPPS_INTERFACE_VERSION008".as_ptr(),
        );
        if user.is_null() || apps.is_null() {
            return Err("Steam's user/apps interface is unavailable".into());
        }
        if !method::<LoggedOn>(user, 1)(user) {
            return Err(
                "Steam is not signed in and online yet. Finish login in Steam, then retry.".into(),
            );
        }
        let steamid = steam_id(user);
        if steamid == 0 {
            return Err("Steam did not identify an active account".into());
        }
        let subscribed = method::<Subscribed>(apps, 6);
        let games: Vec<_> = candidates
            .into_iter()
            .filter(|g| subscribed(apps, g.appid))
            .collect();
        if steam_id(user) != steamid || !method::<LoggedOn>(user, 1)(user) {
            return Err("The Steam account/session changed during lookup. Retry after signing in; the previous list was kept.".into());
        }
        if games.is_empty() {
            return Err("Steam returned no available game licenses yet. Wait for its library to load and retry; the previous list was kept.".into());
        }
        // Session is dropped before the native library, releasing only our pipe.
        drop(session);
        Ok(OwnedLibrary {
            steamid: steamid.to_string(),
            games,
            source: "steam_client".into(),
        })
    }
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "windows"),
    target_arch = "x86_64"
)))]
pub fn probe(_root: &Path) -> Result<OwnedLibrary, String> {
    Err("The Steam client-auth bridge requires 64-bit Windows or Linux.".into())
}

#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    target_arch = "x86_64"
))]
pub(crate) mod proxy {
    use std::ffi::{CStr, c_char, c_void};

    pub(crate) type Object = *mut c_void;

    pub(crate) unsafe fn method<T: Copy>(object: Object, slot: usize) -> T {
        unsafe {
            let table = *(object as *const *const *const c_void);
            std::mem::transmute_copy(&*table.add(slot))
        }
    }

    #[cfg(windows)]
    unsafe fn windows_module_base(addr: *const c_void) -> Option<*const u8> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleExW(
                flags: u32,
                module_name: *const c_void,
                module: *mut *const u8,
            ) -> i32;
        }
        const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x0000_0002;
        const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;
        if addr.is_null() {
            return None;
        }
        let mut module = std::ptr::null();
        let ok = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                addr,
                &mut module,
            )
        };
        (ok != 0 && !module.is_null()).then_some(module)
    }

    #[cfg(windows)]
    unsafe fn windows_image_base(object: Object) -> Option<(*const u8, *const u32)> {
        if object.is_null() {
            return None;
        }
        unsafe {
            let table = *(object as *const *const *const c_void);
            if table.is_null() {
                return None;
            }
            let locator = *table.sub(1) as *const u32;
            if locator.is_null() || *locator != 1 {
                return None;
            }
            let image = (locator as *const u8).sub(*locator.add(5) as usize);
            Some((image, locator))
        }
    }

    pub(crate) unsafe fn identity(object: Object, linux_name: &[u8], windows_name: &[u8]) -> bool {
        if object.is_null() {
            return false;
        }
        unsafe {
            #[cfg(target_os = "linux")]
            {
                let _ = windows_name;
                let table = *(object as *const *const *const c_void);
                if table.is_null() {
                    return false;
                }
                let info = *table.sub(1) as *const *const c_char;
                if info.is_null() || (*info.add(1)).is_null() {
                    return false;
                }
                CStr::from_ptr(*info.add(1)).to_bytes() == linux_name
            }
            #[cfg(windows)]
            {
                let _ = linux_name;
                let Some((image, locator)) = windows_image_base(object) else {
                    return false;
                };
                let name = image.add(*locator.add(3) as usize + 16).cast::<c_char>();
                CStr::from_ptr(name).to_bytes() == windows_name
            }
        }
    }

    pub(crate) struct ModuleMap {
        exec_ranges: Vec<(usize, usize)>,
        read_ranges: Vec<(usize, usize)>,
    }

    #[cfg(target_os = "linux")]
    fn parse_maps_line(line: &str) -> Option<(usize, usize, &str, &str)> {
        let mut iter = line.split_ascii_whitespace();
        let range = iter.next()?;
        let perms = iter.next()?;
        let _offset = iter.next()?;
        let _dev = iter.next()?;
        let inode = iter.next()?;
        let (start_hex, end_hex) = range.split_once('-')?;
        let start = usize::from_str_radix(start_hex, 16).ok()?;
        let end = usize::from_str_radix(end_hex, 16).ok()?;
        let after_inode = (inode.as_ptr() as usize + inode.len()) - line.as_ptr() as usize;
        let pathname = line[after_inode..].trim();
        Some((start, end, perms, pathname))
    }

    impl ModuleMap {
        pub(crate) unsafe fn for_object(object: Object) -> Option<Self> {
            if object.is_null() {
                return None;
            }
            #[cfg(target_os = "linux")]
            unsafe {
                let vtable = *(object as *const *const c_void);
                if vtable.is_null() {
                    return None;
                }
                let mut info: libc::Dl_info = std::mem::zeroed();
                if libc::dladdr(vtable, &mut info) == 0
                    || info.dli_fbase.is_null()
                    || info.dli_fname.is_null()
                {
                    return None;
                }
                let base = info.dli_fbase as usize;
                let path = CStr::from_ptr(info.dli_fname).to_str().ok()?;
                let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
                let mut exec_ranges = Vec::new();
                let mut read_ranges = Vec::new();
                for line in maps.lines() {
                    let Some((start, end, perms, pathname)) = parse_maps_line(line) else {
                        continue;
                    };
                    if start < base || end <= start {
                        continue;
                    }
                    let same_module = pathname == path
                        || pathname.strip_suffix(" (deleted)") == Some(path);
                    if !same_module {
                        continue;
                    }
                    let bytes = perms.as_bytes();
                    if bytes.first() == Some(&b'r') {
                        read_ranges.push((start, end));
                        if bytes.get(2) == Some(&b'x') {
                            exec_ranges.push((start, end));
                        }
                    }
                }
                (!exec_ranges.is_empty() && !read_ranges.is_empty()).then_some(Self {
                    exec_ranges,
                    read_ranges,
                })
            }
            #[cfg(windows)]
            unsafe {
                let vtable = *(object as *const *const c_void);
                let image = windows_module_base(vtable)?;
                if std::slice::from_raw_parts(image, 2) != b"MZ" {
                    return None;
                }
                let dos = std::slice::from_raw_parts(image, 64);
                let pe_off = u32::from_le_bytes(dos[0x3c..0x40].try_into().ok()?) as usize;
                if !(64..=4096).contains(&pe_off) {
                    return None;
                }
                let nt = std::slice::from_raw_parts(image.add(pe_off), 24 + 96);
                if &nt[0..4] != b"PE\0\0" {
                    return None;
                }
                let num_sections = u16::from_le_bytes(nt[6..8].try_into().ok()?) as usize;
                let opt_size = u16::from_le_bytes(nt[20..22].try_into().ok()?) as usize;
                if opt_size < 96 || u16::from_le_bytes(nt[24..26].try_into().ok()?) != 0x20b {
                    return None;
                }
                let size_of_image = u32::from_le_bytes(nt[80..84].try_into().ok()?) as usize;
                let sections_off = pe_off + 24 + opt_size;
                let sections_len = num_sections.min(64) * 40;
                if sections_off
                    .checked_add(sections_len)
                    .is_none_or(|end| end > size_of_image)
                {
                    return None;
                }
                let base = image as usize;
                let sec_bytes = std::slice::from_raw_parts(image.add(sections_off), sections_len);
                let mut exec_ranges = Vec::new();
                let mut read_ranges = Vec::new();
                for chunk in sec_bytes.chunks_exact(40) {
                    let vsize = u32::from_le_bytes(chunk[8..12].try_into().ok()?) as usize;
                    let vaddr = u32::from_le_bytes(chunk[12..16].try_into().ok()?) as usize;
                    let chars = u32::from_le_bytes(chunk[36..40].try_into().ok()?);
                    if vsize == 0
                        || vaddr
                            .checked_add(vsize)
                            .is_none_or(|end| end > size_of_image)
                    {
                        continue;
                    }
                    let start = base + vaddr;
                    let end = start + vsize;
                    if (chars & 0x4000_0000) != 0 {
                        read_ranges.push((start, end));
                        if (chars & 0x2000_0000) != 0 {
                            exec_ranges.push((start, end));
                        }
                    }
                }
                (!exec_ranges.is_empty() && !read_ranges.is_empty()).then_some(Self {
                    exec_ranges,
                    read_ranges,
                })
            }
        }

        pub(crate) fn is_readable(&self, addr: usize, len: usize) -> bool {
            addr.checked_add(len).is_some_and(|end| {
                self.read_ranges
                    .iter()
                    .any(|&(start, stop)| addr >= start && end <= stop)
            })
        }

        pub(crate) unsafe fn code_slice(&self, fn_addr: usize, max_len: usize) -> Option<&[u8]> {
            let &(_, stop) = self
                .exec_ranges
                .iter()
                .find(|&&(start, stop)| fn_addr >= start && fn_addr < stop)?;
            let len = (stop - fn_addr).min(max_len);
            if len < 8 {
                return None;
            }
            Some(unsafe { std::slice::from_raw_parts(fn_addr as *const u8, len) })
        }

        pub(crate) unsafe fn read_cstr(&self, addr: usize, max_len: usize) -> Option<&[u8]> {
            let &(_, stop) = self
                .read_ranges
                .iter()
                .find(|&&(start, stop)| addr >= start && addr < stop)?;
            let len = (stop - addr).min(max_len);
            let slice = unsafe { std::slice::from_raw_parts(addr as *const u8, len) };
            let nul = slice.iter().position(|&b| b == 0)?;
            Some(&slice[..nul])
        }
    }

    pub(crate) unsafe fn slot_code(
        object: Object,
        slot: usize,
        map: &ModuleMap,
        max_len: usize,
    ) -> Option<(usize, &[u8])> {
        if object.is_null() {
            return None;
        }
        unsafe {
            let table = *(object as *const *const *const c_void);
            let entry_addr = (table as usize).checked_add(slot.checked_mul(size_of::<usize>())?)?;
            if !map.is_readable(entry_addr, size_of::<usize>()) {
                return None;
            }
            let fn_addr = *table.add(slot) as usize;
            let code = map.code_slice(fn_addr, max_len)?;
            Some((fn_addr, code))
        }
    }

    unsafe fn vtable_code_addrs(object: Object, map: &ModuleMap, max_slots: usize) -> Vec<usize> {
        if object.is_null() {
            return Vec::new();
        }
        let mut addrs = Vec::new();
        unsafe {
            let table = *(object as *const *const *const c_void);
            for slot in 0..max_slots {
                let Some(entry_addr) =
                    (table as usize).checked_add(slot.saturating_mul(size_of::<usize>()))
                else {
                    break;
                };
                if !map.is_readable(entry_addr, size_of::<usize>()) {
                    break;
                }
                let fn_addr = *table.add(slot) as usize;
                if map.code_slice(fn_addr, 8).is_some() {
                    addrs.push(fn_addr);
                }
            }
        }
        addrs.sort_unstable();
        addrs.dedup();
        addrs
    }

    pub(crate) fn code_references_strings<'a>(
        code: &[u8],
        code_addr: usize,
        iface: &[u8],
        method_name: &[u8],
        read_cstr: impl Fn(usize) -> Option<&'a [u8]>,
    ) -> bool {
        let mut first_iface: Option<usize> = None;
        let mut method_offsets = Vec::new();
        for i in 0..code.len().saturating_sub(6) {
            if matches!(code[i], 0x48 | 0x4c)
                && code[i + 1] == 0x8d
                && (code[i + 2] & 0xc7) == 0x05
            {
                let disp = i32::from_le_bytes([code[i + 3], code[i + 4], code[i + 5], code[i + 6]])
                    as isize;
                let Some(target) = code_addr.checked_add_signed(i as isize + 7 + disp) else {
                    continue;
                };
                if let Some(text) = read_cstr(target) {
                    if text == iface {
                        if first_iface.is_none() {
                            first_iface = Some(i);
                        } else {
                            break;
                        }
                    } else if text == method_name {
                        method_offsets.push(i);
                    }
                }
            }
        }
        first_iface.is_some_and(|iface_off| {
            method_offsets
                .into_iter()
                .any(|method_off| method_off.abs_diff(iface_off) <= 64)
        })
    }

    unsafe fn slot_references_strings_bounded(
        object: Object,
        slot: usize,
        map: &ModuleMap,
        sorted_fns: &[usize],
        iface: &[u8],
        method_name: &[u8],
    ) -> bool {
        let Some((fn_addr, code)) = (unsafe { slot_code(object, slot, map, 384) }) else {
            return false;
        };
        let next_idx = sorted_fns.partition_point(|&addr| addr <= fn_addr);
        let limit = sorted_fns
            .get(next_idx)
            .map_or(code.len(), |&next| code.len().min(next - fn_addr));
        code_references_strings(&code[..limit], fn_addr, iface, method_name, |addr| unsafe {
            map.read_cstr(addr, 96)
        })
    }

    pub(crate) unsafe fn find_verified_slot(
        object: Object,
        map: &ModuleMap,
        iface: &[u8],
        method_name: &[u8],
        hint: usize,
        max_slots: usize,
    ) -> Option<usize> {
        let sorted_fns = unsafe { vtable_code_addrs(object, map, max_slots) };
        if hint < max_slots
            && unsafe {
                slot_references_strings_bounded(object, hint, map, &sorted_fns, iface, method_name)
            }
        {
            return Some(hint);
        }
        let start = hint.saturating_sub(48);
        let end = (hint + 48).min(max_slots);
        for slot in start..end {
            if slot != hint
                && unsafe {
                    slot_references_strings_bounded(
                        object,
                        slot,
                        map,
                        &sorted_fns,
                        iface,
                        method_name,
                    )
                }
            {
                return Some(slot);
            }
        }
        (0..max_slots).find(|&slot| {
            (slot < start || slot >= end)
                && unsafe {
                    slot_references_strings_bounded(
                        object,
                        slot,
                        map,
                        &sorted_fns,
                        iface,
                        method_name,
                    )
                }
        })
    }
}

/// Entrypoint used by the desktop executable before starting the UI.
pub fn helper(root: &Path, result: &Path) {
    let output = std::panic::catch_unwind(|| probe(root))
        .unwrap_or_else(|_| Err("Steam cache parsing failed".into()));
    if let Ok(json) = serde_json::to_vec(&output) {
        let _ = fs::write(result, json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_library_path_strips_verbatim_prefix_and_normalizes_separators() {
        assert_eq!(
            windows_library_path(Path::new(r"\\?\C:\Program Files (x86)\Steam\steamclient64.dll")),
            std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamclient64.dll")
        );
        assert_eq!(
            windows_library_path(Path::new(r"\\?\UNC\nas\games\Steam/bin/win64/steamclient64.dll")),
            std::path::PathBuf::from(r"\\nas\games\Steam\bin\win64\steamclient64.dll")
        );
        assert_eq!(
            windows_library_path(Path::new(r"C:\Steam/steamclient64.dll")),
            std::path::PathBuf::from(r"C:\Steam\steamclient64.dll")
        );
    }

    #[test]
    fn malformed_cache_is_an_error_not_an_empty_owned_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("appinfo.vdf");
        fs::write(&path, b"not an appinfo file").unwrap();
        assert!(catalog(&path).is_err());
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "windows"),
        target_arch = "x86_64"
    ))]
    #[test]
    fn native_abi_filters_catalog_and_releases_its_own_pipe() {
        use std::process::Command;
        let dir = tempfile::tempdir().unwrap();
        #[cfg(target_os = "linux")]
        fs::create_dir_all(dir.path().join("linux64")).unwrap();
        fs::create_dir_all(dir.path().join("appcache")).unwrap();
        let library = if cfg!(windows) {
            dir.path().join("steamclient64.dll")
        } else {
            dir.path().join("linux64/steamclient.so")
        };
        let status = Command::new("cc")
            .args(["-shared", "-fPIC", "-o"])
            .arg(library)
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/steamclient.c"))
            .status()
            .unwrap();
        assert!(status.success());
        let mut entries = Vec::new();
        for (id, name, kind) in [
            (42u32, "Licensed fixture", "game"),
            (43u32, "Unlicensed fixture", "game"),
            (44u32, "Preview without a demo suffix", "demo"),
        ] {
            let mut kv = vec![0];
            kv.extend(0u32.to_le_bytes()); // appinfo
            kv.push(0);
            kv.extend(1u32.to_le_bytes()); // common
            kv.push(1);
            kv.extend(2u32.to_le_bytes());
            kv.extend(name.as_bytes());
            kv.push(0);
            kv.push(1);
            kv.extend(3u32.to_le_bytes());
            kv.extend(kind.as_bytes());
            kv.push(0);
            kv.extend([8, 8, 8]);
            entries.extend(id.to_le_bytes());
            entries.extend((60u32 + kv.len() as u32).to_le_bytes());
            entries.extend([0u8; 60]);
            entries.extend(kv);
        }
        entries.extend(0u32.to_le_bytes());
        let mut bytes = 0x07564429u32.to_le_bytes().to_vec();
        bytes.extend(1u32.to_le_bytes());
        bytes.extend((16u64 + entries.len() as u64).to_le_bytes());
        bytes.extend(entries);
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(b"appinfo\0common\0name\0type\0");
        fs::write(dir.path().join("appcache/appinfo.vdf"), bytes).unwrap();
        assert!(
            catalog(&dir.path().join("appcache/appinfo.vdf"))
                .unwrap()
                .iter()
                .any(|g| g.appid == 44 && g.is_demo)
        );
        let owned = probe(dir.path()).unwrap();
        assert_eq!(owned.steamid, "76561198000000000");
        assert_eq!(owned.source, "steam_client");
        assert_eq!(owned.games.len(), 1);
        assert_eq!(owned.games[0].appid, 42);
        // Fixture refuses a new pipe if the previous pipe/user were not released.
        assert!(probe(dir.path()).is_ok());
    }

    fn build_v42_shard(shard_idx: u32, apps: &[(u32, &str, &str)], compat: Option<(&str, i32, &str)>) -> Vec<u8> {
        let mut strings: Vec<String> = vec![
            "appinfo".into(),
            "common".into(),
            "name".into(),
            "type".into(),
            "extended".into(),
            "compat_tools".into(),
            "appid".into(),
            "aliases".into(),
        ];
        if let Some((tool_name, _, _)) = compat {
            strings.push(tool_name.into());
        }
        let mut str_bytes = Vec::new();
        for s in &strings {
            str_bytes.extend_from_slice(s.as_bytes());
            str_bytes.push(0);
        }

        let mut entries = Vec::new();
        let mut kv_blob = Vec::new();
        for &(id, name, kind) in apps {
            let mut kv = vec![0u8; 20];
            kv.push(0);
            kv.extend(0u32.to_le_bytes()); // appinfo
            kv.push(0);
            kv.extend(1u32.to_le_bytes()); // common
            kv.push(1);
            kv.extend(2u32.to_le_bytes()); // name
            kv.extend_from_slice(name.as_bytes());
            kv.push(0);
            kv.push(1);
            kv.extend(3u32.to_le_bytes()); // type
            kv.extend_from_slice(kind.as_bytes());
            kv.push(0);
            kv.push(8); // end common
            if let Some((_, tool_appid, aliases)) = compat {
                kv.push(0);
                kv.extend(4u32.to_le_bytes()); // extended
                kv.push(0);
                kv.extend(5u32.to_le_bytes()); // compat_tools
                kv.push(0);
                kv.extend(8u32.to_le_bytes()); // tool_name
                kv.push(2);
                kv.extend(6u32.to_le_bytes()); // appid (i32)
                kv.extend(tool_appid.to_le_bytes());
                kv.push(1);
                kv.extend(7u32.to_le_bytes()); // aliases
                kv.extend_from_slice(aliases.as_bytes());
                kv.push(0);
                kv.extend([8, 8, 8]); // end tool, compat_tools, extended
            }
            kv.extend([8, 8]); // end appinfo, root

            let kv_off = kv_blob.len() as u32;
            let kv_size = kv.len() as u32;
            kv_blob.extend_from_slice(&kv);

            entries.extend(id.to_le_bytes());
            entries.extend(kv_off.to_le_bytes());
            entries.extend(kv_size.to_le_bytes());
            entries.extend([0u8; 68]); // 80-byte entry stride matching Steam v42
        }

        let app_count = apps.len() as u32;
        let str_count = if app_count == 0 {
            str_bytes.clear();
            0u32
        } else {
            strings.len() as u32
        };
        let mut out = Vec::new();
        out.extend(APPINFO_V42_MAGIC.to_le_bytes());
        out.extend(1u32.to_le_bytes()); // universe
        out.extend(shard_idx.to_le_bytes());
        out.extend(256u32.to_le_bytes());
        out.extend(app_count.to_le_bytes());
        out.extend((entries.len() as u32).to_le_bytes());
        out.extend(str_count.to_le_bytes());
        out.extend((str_bytes.len() as u32).to_le_bytes());
        out.extend((kv_blob.len() as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(entries);
        out.extend(str_bytes);
        out.extend(kv_blob);
        out
    }

    #[test]
    fn parses_sharded_v42_appinfo_catalog_and_compat_tools() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("appcache/appinfo");
        fs::create_dir_all(&shard_dir).unwrap();
        // Empty 44-byte shard alongside populated shards
        fs::write(shard_dir.join("appinfo_00.vdf"), build_v42_shard(0, &[], None)).unwrap();
        fs::write(
            shard_dir.join("appinfo_01.vdf"),
            build_v42_shard(
                1,
                &[
                    (881100, "Noita", "Game"),
                    (999001, "Steamworks Redist", "Tool"),
                ],
                Some(("proton_experimental", 1493710, "proton-experimental,proton-11")),
            ),
        )
        .unwrap();
        fs::write(
            shard_dir.join("appinfo_ff.vdf"),
            build_v42_shard(255, &[(44, "Demo Game", "Demo")], None),
        )
        .unwrap();

        let games = catalog_for_root(dir.path()).unwrap();
        assert_eq!(games.len(), 2);
        assert!(games.iter().any(|g| g.appid == 881100 && g.name == "Noita" && !g.is_demo));
        assert!(games.iter().any(|g| g.appid == 44 && g.name == "Demo Game" && g.is_demo));
        assert_eq!(compat_tool_appid(dir.path(), "proton_experimental"), Some(1493710));
        assert_eq!(compat_tool_appid(dir.path(), "proton-experimental"), Some(1493710));
        assert_eq!(compat_tool_appid(dir.path(), "missing_tool"), None);
    }
}
