use crate::steam::social::{
    ActiveChatSession, ChatMessage, FriendGame, FriendInfo, GameInvite, PersonaState, SelfProfile,
    SocialCapabilities, SocialCommand, SocialEvent, clean_steam_bbcode, parse_invite_from_text,
};
use prost::Message;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn helper(root: &Path, avatar_dir: &Path) {
    let result = std::panic::catch_unwind(|| run_loop(root, avatar_dir));
    if let Err(_) = result {
        emit(&SocialEvent::Disconnected {
            reason: "Steam social helper terminated unexpectedly".into(),
        });
    }
}

fn emit(event: &SocialEvent) {
    if let Ok(line) = serde_json::to_string(event) {
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }
}

#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
fn run_loop(_root: &Path, _avatar_dir: &Path) {
    emit(&SocialEvent::Disconnected {
        reason: "Steam social bridge requires 64-bit Linux or Windows".into(),
    });
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn run_loop(root: &Path, avatar_dir: &Path) {
    let _ = fs::create_dir_all(avatar_dir);
    let mut bridge = match NativeBridge::connect(root, avatar_dir) {
        Ok(b) => b,
        Err(reason) => {
            emit(&SocialEvent::Disconnected { reason });
            return;
        }
    };

    let (cmd_tx, cmd_rx) = mpsc::channel::<SocialCommand>();
    let (closed_tx, closed_rx) = mpsc::channel::<()>();
    thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(cmd) = serde_json::from_str::<SocialCommand>(trimmed) {
                let shutdown = matches!(cmd, SocialCommand::Shutdown);
                if cmd_tx.send(cmd).is_err() || shutdown {
                    break;
                }
            }
        }
        let _ = closed_tx.send(());
    });

    bridge.emit_ready();

    let rotate_cross_ns = cfg!(target_os = "linux")
        && root
            .to_string_lossy()
            .contains("com.valvesoftware.Steam");
    let mut last_rotate = Instant::now();
    let mut last_session_poll = Instant::now();
    let mut last_poll = Instant::now();
    loop {
        if closed_rx.try_recv().is_ok() {
            break;
        }
        let rotate_threshold = if bridge.has_pending_unified() {
            Duration::from_millis(1650)
        } else {
            Duration::from_millis(1200)
        };
        if rotate_cross_ns && last_rotate.elapsed() >= rotate_threshold {
            last_rotate = Instant::now();
            if let Err(reason) = bridge.rotate_pipe() {
                emit(&SocialEvent::Disconnected { reason });
                break;
            }
        }
        let mut shutdown = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            if matches!(cmd, SocialCommand::Shutdown) {
                shutdown = true;
                break;
            }
            bridge.handle_command(cmd);
        }
        if shutdown {
            break;
        }
        if !bridge.pump_callbacks() {
            emit(&SocialEvent::Disconnected {
                reason: "Steam client session ended".into(),
            });
            break;
        }
        if last_session_poll.elapsed() >= Duration::from_millis(1500) {
            last_session_poll = Instant::now();
            bridge.poll_active_sessions();
        }
        if last_poll.elapsed() >= Duration::from_secs(6) {
            last_poll = Instant::now();
            if !bridge.is_logged_on() {
                emit(&SocialEvent::Disconnected {
                    reason: "Steam account signed out".into(),
                });
                break;
            }
            bridge.refresh_self();
            bridge.refresh_active_games();
        }
        thread::sleep(Duration::from_millis(50));
    }
    bridge.restore_muted_friend_sync();
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod native {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_void};

    pub type Object = *mut c_void;

    const STEAM_ID_BASE: u64 = 76561197960265728;
    const FRIEND_FLAG_IMMEDIATE: i32 = 0x04;

    const CB_PERSONA_STATE_CHANGE: i32 = 304;
    const CB_AVATAR_IMAGE_LOADED: i32 = 331;
    const CB_FRIEND_RICH_PRESENCE_UPDATE: i32 = 336;
    const CB_GAME_CONNECTED_FRIEND_CHAT_MSG: i32 = 343;
    const CB_LOBBY_INVITE: i32 = 503;
    const CB_UNIFIED_MESSAGES_SEND_METHOD_RESULT: i32 = 2501;

    #[derive(Clone, PartialEq, Message)]
    struct GetRecentMessagesRequest {
        #[prost(fixed64, optional, tag = "1")]
        steamid1: Option<u64>,
        #[prost(fixed64, optional, tag = "2")]
        steamid2: Option<u64>,
        #[prost(uint32, optional, tag = "3")]
        count: Option<u32>,
        #[prost(bool, optional, tag = "4")]
        most_recent_conversation: Option<bool>,
        #[prost(bool, optional, tag = "6")]
        bbcode_format: Option<bool>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct UnifiedFriendMessage {
        #[prost(uint32, optional, tag = "1")]
        accountid: Option<u32>,
        #[prost(uint32, optional, tag = "2")]
        timestamp: Option<u32>,
        #[prost(string, optional, tag = "3")]
        message: Option<String>,
        #[prost(uint32, optional, tag = "4")]
        ordinal: Option<u32>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct GetRecentMessagesResponse {
        #[prost(message, repeated, tag = "1")]
        messages: Vec<UnifiedFriendMessage>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct GetActiveMessageSessionsRequest {
        #[prost(bool, optional, tag = "2")]
        only_sessions_with_messages: Option<bool>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct UnifiedMessageSession {
        #[prost(uint32, optional, tag = "1")]
        accountid_friend: Option<u32>,
        #[prost(uint32, optional, tag = "2")]
        last_message: Option<u32>,
        #[prost(uint32, optional, tag = "3")]
        last_view: Option<u32>,
        #[prost(uint32, optional, tag = "4")]
        unread_message_count: Option<u32>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct GetActiveMessageSessionsResponse {
        #[prost(message, repeated, tag = "1")]
        message_sessions: Vec<UnifiedMessageSession>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct AckMessageNotification {
        #[prost(fixed64, optional, tag = "1")]
        steamid_partner: Option<u64>,
        #[prost(uint32, optional, tag = "2")]
        timestamp: Option<u32>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct SendFriendMessageRequest {
        #[prost(fixed64, optional, tag = "1")]
        steamid: Option<u64>,
        #[prost(int32, optional, tag = "2")]
        chat_entry_type: Option<i32>,
        #[prost(string, optional, tag = "3")]
        message: Option<String>,
        #[prost(bool, optional, tag = "4")]
        contains_bbcode: Option<bool>,
        #[prost(bool, optional, tag = "5")]
        echo_to_sender: Option<bool>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct SendFriendMessageResponse {
        #[prost(uint32, optional, tag = "2")]
        server_timestamp: Option<u32>,
    }

    #[derive(Clone, PartialEq, Message, serde::Serialize, serde::Deserialize)]
    struct PerFriendPreferencesProto {
        #[prost(fixed32, optional, tag = "1")]
        accountid: Option<u32>,
        #[prost(string, optional, tag = "2")]
        nickname: Option<String>,
        #[prost(int32, optional, tag = "3")]
        notifications_showingame: Option<i32>,
        #[prost(int32, optional, tag = "4")]
        notifications_showonline: Option<i32>,
        #[prost(int32, optional, tag = "5")]
        notifications_showmessages: Option<i32>,
        #[prost(int32, optional, tag = "6")]
        sounds_showingame: Option<i32>,
        #[prost(int32, optional, tag = "7")]
        sounds_showonline: Option<i32>,
        #[prost(int32, optional, tag = "8")]
        sounds_showmessages: Option<i32>,
        #[prost(int32, optional, tag = "9")]
        notifications_sendmobile: Option<i32>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct GetPerFriendPreferencesResponse {
        #[prost(message, repeated, tag = "1")]
        preferences: Vec<PerFriendPreferencesProto>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct SetPerFriendPreferencesRequest {
        #[prost(message, optional, tag = "1")]
        preferences: Option<PerFriendPreferencesProto>,
    }

    const NOTIF_SETTING_NEVER: i32 = 2;

    #[derive(Clone, Copy)]
    enum PendingUnified {
        RecentMessages { friend_id: u64 },
        ActiveSessions,
        SendMessage { request_id: u64, friend_id: u64 },
        GetPerFriendPreferences,
        SetPerFriendPreferences,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FriendGameInfoRaw {
        game_id: u64,
        game_ip: u32,
        game_port: u16,
        query_port: u16,
        lobby_id: u64,
    }

    #[repr(C)]
    struct CallbackMsg {
        h_steam_user: i32,
        i_callback: i32,
        pub_param: *const u8,
        cub_param: i32,
    }

    #[derive(Clone, Copy, Default)]
    struct ClientFriendsSlots {
        set_persona_state: Option<usize>,
        get_friend_game_extra_info: Option<usize>,
        get_chat_messages_count: Option<usize>,
        get_chat_message: Option<usize>,
        send_msg_to_friend: Option<usize>,
        get_friend_rich_presence: Option<usize>,
        get_friend_rich_presence_key_count: Option<usize>,
        get_friend_rich_presence_key_by_index: Option<usize>,
        request_friend_rich_presence: Option<usize>,
        notify_game_server_change: Option<usize>,
        notify_lobby_join: Option<usize>,
        notify_rich_presence_join: Option<usize>,
        invite_user_to_game: Option<usize>,
        get_count_friends_with_offline_messages: Option<usize>,
        get_friend_with_offline_message: Option<usize>,
        clear_friend_has_offline_message: Option<usize>,
    }

    #[derive(Clone, Copy, Default)]
    struct ClientMatchmakingSlots {
        invite_user_to_lobby: Option<usize>,
    }

    unsafe fn method<T: Copy>(object: Object, slot: usize) -> T {
        unsafe { std::mem::transmute_copy(&*(*(object as *const *const *const c_void)).add(slot)) }
    }

    unsafe fn steam_id_from_user(user: Object) -> u64 {
        #[cfg(target_os = "linux")]
        unsafe {
            method::<unsafe extern "C" fn(Object) -> u64>(user, 2)(user)
        }
        #[cfg(windows)]
        unsafe {
            let mut id = 0u64;
            method::<unsafe extern "C" fn(Object, *mut u64) -> *mut u64>(user, 2)(user, &mut id);
            id
        }
    }

    unsafe fn friend_by_index(friends: Object, index: i32) -> u64 {
        #[cfg(target_os = "linux")]
        unsafe {
            method::<unsafe extern "C" fn(Object, i32, i32) -> u64>(friends, 4)(
                friends,
                index,
                FRIEND_FLAG_IMMEDIATE,
            )
        }
        #[cfg(windows)]
        unsafe {
            let mut id = 0u64;
            method::<unsafe extern "C" fn(Object, *mut u64, i32, i32) -> *mut u64>(friends, 4)(
                friends,
                &mut id,
                index,
                FRIEND_FLAG_IMMEDIATE,
            );
            id
        }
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
                if info.is_null() || (*info.add(1)).is_null() {
                    return false;
                }
                CStr::from_ptr(*info.add(1)).to_bytes() == linux_name
            }
            #[cfg(windows)]
            {
                let _ = linux_name;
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

    #[cfg(target_os = "linux")]
    struct ModuleBounds {
        base: usize,
        end: usize,
    }

    #[cfg(target_os = "linux")]
    fn module_bounds_for(addr: *const c_void) -> Option<ModuleBounds> {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        if unsafe { libc::dladdr(addr, &mut info) } == 0 || info.dli_fbase.is_null() {
            return None;
        }
        let base = info.dli_fbase as usize;
        let path = unsafe { CStr::from_ptr(info.dli_fname) }.to_str().ok()?;
        let maps = fs::read_to_string("/proc/self/maps").ok()?;
        let mut max_end = base;
        for line in maps.lines() {
            if !line.contains(path) {
                continue;
            }
            let Some(range) = line.split_whitespace().next() else {
                continue;
            };
            let Some((start_hex, end_hex)) = range.split_once('-') else {
                continue;
            };
            let (Ok(start), Ok(end)) = (
                usize::from_str_radix(start_hex, 16),
                usize::from_str_radix(end_hex, 16),
            ) else {
                continue;
            };
            if start >= base && end > max_end {
                max_end = end;
            }
        }
        (max_end > base).then_some(ModuleBounds { base, end: max_end })
    }

    #[cfg(windows)]
    struct ModuleBounds {
        base: usize,
        end: usize,
    }

    #[cfg(windows)]
    fn module_bounds_for(addr: *const c_void) -> Option<ModuleBounds> {
        unsafe {
            let table = *(addr as *const *const *const c_void);
            let locator = *table.sub(1) as *const u32;
            if locator.is_null() || *locator != 1 {
                return None;
            }
            let image = (locator as *const u8).sub(*locator.add(5) as usize);
            let e_lfanew = u32::from_le_bytes(*(image.add(0x3c) as *const [u8; 4])) as usize;
            let size_of_image =
                u32::from_le_bytes(*(image.add(e_lfanew + 0x50) as *const [u8; 4])) as usize;
            let base = image as usize;
            Some(ModuleBounds {
                base,
                end: base + size_of_image,
            })
        }
    }

    unsafe fn slot_references_strings(
        object: Object,
        slot: usize,
        bounds: &ModuleBounds,
        iface: &[u8],
        method_name: &[u8],
    ) -> bool {
        let fn_addr: *const u8 = unsafe { method(object, slot) };
        let fn_usize = fn_addr as usize;
        if fn_usize < bounds.base || fn_usize + 320 > bounds.end {
            return false;
        }
        let code = unsafe { std::slice::from_raw_parts(fn_addr, 320) };
        let mut saw_iface = false;
        let mut saw_method = false;
        for i in 0..code.len().saturating_sub(7) {
            if matches!(code[i], 0x48 | 0x4c)
                && code[i + 1] == 0x8d
                && (code[i + 2] & 0xc7) == 0x05
            {
                let disp = i32::from_le_bytes([code[i + 3], code[i + 4], code[i + 5], code[i + 6]])
                    as isize;
                let Some(target) = fn_usize.checked_add_signed(i as isize + 7 + disp) else {
                    continue;
                };
                if target < bounds.base || target + 64 > bounds.end {
                    continue;
                }
                let slice = unsafe { std::slice::from_raw_parts(target as *const u8, 64) };
                if let Some(nul) = slice.iter().position(|&b| b == 0) {
                    let s = &slice[..nul];
                    if s == iface {
                        saw_iface = true;
                    } else if s == method_name {
                        saw_method = true;
                    }
                    if saw_iface && saw_method {
                        return true;
                    }
                }
            }
        }
        false
    }

    unsafe fn find_verified_slot(
        object: Object,
        bounds: &ModuleBounds,
        iface: &[u8],
        method_name: &[u8],
        hint: usize,
        max_slots: usize,
    ) -> Option<usize> {
        if hint < max_slots
            && unsafe { slot_references_strings(object, hint, bounds, iface, method_name) }
        {
            return Some(hint);
        }
        let start = hint.saturating_sub(48);
        let end = (hint + 48).min(max_slots);
        for slot in start..end {
            if slot != hint
                && unsafe { slot_references_strings(object, slot, bounds, iface, method_name) }
            {
                return Some(slot);
            }
        }
        for slot in 0..max_slots {
            if (slot < start || slot >= end)
                && unsafe { slot_references_strings(object, slot, bounds, iface, method_name) }
            {
                return Some(slot);
            }
        }
        None
    }

    unsafe fn read_cstr(ptr: *const c_char) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    pub struct NativeBridge {
        _library: libloading::Library,
        client: Object,
        engine: Object,
        pipe: i32,
        user_handle: i32,
        steam_user: Object,
        steam_friends: Object,
        steam_utils: Object,
        steam_unified_messages: Option<Object>,
        client_friends: Option<Object>,
        cf_slots: ClientFriendsSlots,
        client_matchmaking: Option<Object>,
        cmm_slots: ClientMatchmakingSlots,
        b_get_callback: unsafe extern "C" fn(i32, *mut CallbackMsg) -> bool,
        free_last_callback: unsafe extern "C" fn(i32),
        root: PathBuf,
        avatar_dir: PathBuf,
        avatar_cache: HashMap<u64, (i32, PathBuf)>,
        self_id: u64,
        next_msg_id: u64,
        next_unified_ctx: u64,
        pending_unified: HashMap<u64, PendingUnified>,
        sessions_initialized: bool,
        session_state: HashMap<u64, (u64, u32)>,
        prefs_loaded: bool,
        per_friend_prefs: HashMap<u32, PerFriendPreferencesProto>,
        muted_friend: Option<(u64, PerFriendPreferencesProto)>,
        desired_active_chat: Option<u64>,
        last_game_fingerprint: HashMap<u64, (u32, u64, String)>,
    }

    impl Drop for NativeBridge {
        fn drop(&mut self) {
            unsafe {
                let _ = method::<unsafe extern "C" fn(Object, bool) -> bool>(self.steam_friends, 64)(
                    self.steam_friends,
                    false,
                );
                if self.user_handle != 0 {
                    method::<unsafe extern "C" fn(Object, i32, i32)>(self.client, 4)(
                        self.client,
                        self.pipe,
                        self.user_handle,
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

    impl NativeBridge {
        pub fn connect(root: &Path, avatar_dir: &Path) -> Result<Self, String> {
            type CreateFn = unsafe extern "C" fn(*const c_char, *mut i32) -> Object;
            type GetIfFn = unsafe extern "C" fn(Object, i32, i32, *const c_char) -> Object;
            type GetUtilsFn = unsafe extern "C" fn(Object, i32, *const c_char) -> Object;

            unsafe {
                let library = crate::steam_ipc::client_library(root)?;
                let create: CreateFn = *library
                    .get::<CreateFn>(b"CreateInterface\0")
                    .map_err(|_| "Steam client factory unavailable".to_owned())?;
                let b_get_callback: unsafe extern "C" fn(i32, *mut CallbackMsg) -> bool = *library
                    .get(b"Steam_BGetCallback\0")
                    .map_err(|_| "Steam callback pump unavailable".to_owned())?;
                let free_last_callback: unsafe extern "C" fn(i32) = *library
                    .get(b"Steam_FreeLastCallback\0")
                    .map_err(|_| "Steam callback release unavailable".to_owned())?;

                let client = create(c"SteamClient017".as_ptr(), std::ptr::null_mut());
                if client.is_null() {
                    return Err("SteamClient017 unavailable".into());
                }
                let pipe = method::<unsafe extern "C" fn(Object) -> i32>(client, 0)(client);
                if pipe == 0 {
                    return Err("Steam is not running".into());
                }
                let user_handle =
                    method::<unsafe extern "C" fn(Object, i32) -> i32>(client, 2)(client, pipe);
                if user_handle == 0 {
                    method::<unsafe extern "C" fn(Object, i32) -> bool>(client, 1)(client, pipe);
                    return Err("Steam is not signed in".into());
                }

                let release_on_err = |msg: &str| -> String {
                    method::<unsafe extern "C" fn(Object, i32, i32)>(client, 4)(
                        client,
                        pipe,
                        user_handle,
                    );
                    method::<unsafe extern "C" fn(Object, i32) -> bool>(client, 1)(client, pipe);
                    msg.to_owned()
                };

                let steam_user = method::<GetIfFn>(client, 5)(
                    client,
                    user_handle,
                    pipe,
                    c"SteamUser019".as_ptr(),
                );
                let steam_friends = method::<GetIfFn>(client, 8)(
                    client,
                    user_handle,
                    pipe,
                    c"SteamFriends017".as_ptr(),
                );
                let steam_utils = method::<GetUtilsFn>(client, 9)(
                    client,
                    pipe,
                    c"SteamUtils010".as_ptr(),
                );
                if steam_user.is_null() || steam_friends.is_null() || steam_utils.is_null() {
                    return Err(release_on_err("Steam friends interfaces unavailable"));
                }
                let um_ptr = method::<GetIfFn>(client, 12)(
                    client,
                    user_handle,
                    pipe,
                    c"STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001".as_ptr(),
                );
                let steam_unified_messages = (!um_ptr.is_null()).then_some(um_ptr);

                if !method::<unsafe extern "C" fn(Object) -> bool>(steam_user, 1)(steam_user) {
                    return Err(release_on_err("Steam is currently offline or signing in"));
                }
                let self_id = steam_id_from_user(steam_user);
                if self_id == 0 {
                    return Err(release_on_err("No active Steam account"));
                }

                let engine = create(
                    c"CLIENTENGINE_INTERFACE_VERSION005".as_ptr(),
                    std::ptr::null_mut(),
                );
                let mut client_friends = None;
                let mut cf_slots = ClientFriendsSlots::default();
                let mut client_matchmaking = None;
                let mut cmm_slots = ClientMatchmakingSlots::default();

                if !engine.is_null() {
                    let cf = method::<GetIfFn>(engine, 13)(
                        engine,
                        user_handle,
                        pipe,
                        c"CLIENTFRIENDS_INTERFACE_VERSION001".as_ptr(),
                    );
                    if identity(cf, b"17IClientFriendsMap", b".?AVIClientFriendsMap@@") {
                        #[cfg(target_os = "linux")]
                        let probe_ptr = *(cf as *const *const c_void);
                        #[cfg(windows)]
                        let probe_ptr = cf as *const c_void;
                        if let Some(bounds) = module_bounds_for(probe_ptr) {
                            let find = |name: &[u8], hint: usize| {
                                find_verified_slot(cf, &bounds, b"IClientFriends", name, hint, 260)
                            };
                            cf_slots = ClientFriendsSlots {
                                set_persona_state: find(b"SetPersonaState", 5),
                                get_friend_game_extra_info: find(
                                    b"GetFriendGamePlayedExtraInfo",
                                    24,
                                ),
                                get_chat_messages_count: find(b"GetChatMessagesCount", 53),
                                get_chat_message: find(b"GetChatMessage", 54),
                                send_msg_to_friend: find(b"SendMsgToFriend", 55),
                                get_friend_rich_presence: find(b"GetFriendRichPresence", 93),
                                get_friend_rich_presence_key_count: find(
                                    b"GetFriendRichPresenceKeyCount",
                                    94,
                                ),
                                get_friend_rich_presence_key_by_index: find(
                                    b"GetFriendRichPresenceKeyByIndex",
                                    95,
                                ),
                                request_friend_rich_presence: find(
                                    b"RequestFriendRichPresence",
                                    96,
                                ),
                                notify_game_server_change: find(
                                    b"NotifyGameServerChangeRequested",
                                    193,
                                ),
                                notify_lobby_join: find(b"NotifyLobbyJoinRequested", 194),
                                notify_rich_presence_join: find(
                                    b"NotifyRichPresenceJoinRequested",
                                    195,
                                ),
                                invite_user_to_game: find(b"InviteUserToGame", 215),
                                get_count_friends_with_offline_messages: find(
                                    b"GetCountFriendsWithOfflineMessages",
                                    225,
                                ),
                                get_friend_with_offline_message: find(
                                    b"GetFriendWithOfflineMessage",
                                    226,
                                ),
                                clear_friend_has_offline_message: find(
                                    b"ClearFriendHasOfflineMessage",
                                    227,
                                ),
                            };
                            client_friends = Some(cf);
                        }
                    }

                    let cmm = method::<GetIfFn>(engine, 16)(
                        engine,
                        user_handle,
                        pipe,
                        c"CLIENTMATCHMAKING_INTERFACE_VERSION001".as_ptr(),
                    );
                    if identity(
                        cmm,
                        b"21IClientMatchmakingMap",
                        b".?AVIClientMatchmakingMap@@",
                    ) {
                        #[cfg(target_os = "linux")]
                        let probe_ptr = *(cmm as *const *const c_void);
                        #[cfg(windows)]
                        let probe_ptr = cmm as *const c_void;
                        if let Some(bounds) = module_bounds_for(probe_ptr) {
                            cmm_slots = ClientMatchmakingSlots {
                                invite_user_to_lobby: find_verified_slot(
                                    cmm,
                                    &bounds,
                                    b"IClientMatchmaking",
                                    b"InviteUserToLobby",
                                    16,
                                    64,
                                ),
                            };
                            client_matchmaking = Some(cmm);
                        }
                    }
                }

                let _ = method::<unsafe extern "C" fn(Object, bool) -> bool>(steam_friends, 64)(
                    steam_friends,
                    true,
                );

                Ok(Self {
                    _library: library,
                    client,
                    engine,
                    pipe,
                    user_handle,
                    steam_user,
                    steam_friends,
                    steam_utils,
                    steam_unified_messages,
                    client_friends,
                    cf_slots,
                    client_matchmaking,
                    cmm_slots,
                    b_get_callback,
                    free_last_callback,
                    root: root.to_path_buf(),
                    avatar_dir: avatar_dir.to_path_buf(),
                    avatar_cache: HashMap::new(),
                    self_id,
                    next_msg_id: 1,
                    next_unified_ctx: 1,
                    pending_unified: HashMap::new(),
                    sessions_initialized: false,
                    session_state: HashMap::new(),
                    prefs_loaded: false,
                    per_friend_prefs: HashMap::new(),
                    muted_friend: None,
                    desired_active_chat: None,
                    last_game_fingerprint: HashMap::new(),
                })
            }
        }

        pub fn has_pending_unified(&self) -> bool {
            !self.pending_unified.is_empty()
        }

        pub fn rotate_pipe(&mut self) -> Result<(), String> {
            type GetIfFn = unsafe extern "C" fn(Object, i32, i32, *const c_char) -> Object;
            type GetUtilsFn = unsafe extern "C" fn(Object, i32, *const c_char) -> Object;

            let _ = self.pump_callbacks();
            let replay: Vec<PendingUnified> = self.pending_unified.drain().map(|(_, p)| p).collect();
            unsafe {
                let _ = method::<unsafe extern "C" fn(Object, bool) -> bool>(
                    self.steam_friends,
                    64,
                )(self.steam_friends, false);
                if self.user_handle != 0 {
                    method::<unsafe extern "C" fn(Object, i32, i32)>(self.client, 4)(
                        self.client,
                        self.pipe,
                        self.user_handle,
                    );
                    self.user_handle = 0;
                }
                if self.pipe != 0 {
                    method::<unsafe extern "C" fn(Object, i32) -> bool>(self.client, 1)(
                        self.client,
                        self.pipe,
                    );
                    self.pipe = 0;
                }

                let pipe = method::<unsafe extern "C" fn(Object) -> i32>(self.client, 0)(self.client);
                if pipe == 0 {
                    return Err("Steam is not running".into());
                }
                let user_handle = method::<unsafe extern "C" fn(Object, i32) -> i32>(self.client, 2)(
                    self.client,
                    pipe,
                );
                if user_handle == 0 {
                    method::<unsafe extern "C" fn(Object, i32) -> bool>(self.client, 1)(
                        self.client,
                        pipe,
                    );
                    return Err("Steam is not signed in".into());
                }
                let steam_user = method::<GetIfFn>(self.client, 5)(
                    self.client,
                    user_handle,
                    pipe,
                    c"SteamUser019".as_ptr(),
                );
                let steam_friends = method::<GetIfFn>(self.client, 8)(
                    self.client,
                    user_handle,
                    pipe,
                    c"SteamFriends017".as_ptr(),
                );
                let steam_utils = method::<GetUtilsFn>(self.client, 9)(
                    self.client,
                    pipe,
                    c"SteamUtils010".as_ptr(),
                );
                if steam_user.is_null() || steam_friends.is_null() || steam_utils.is_null() {
                    method::<unsafe extern "C" fn(Object, i32, i32)>(self.client, 4)(
                        self.client,
                        pipe,
                        user_handle,
                    );
                    method::<unsafe extern "C" fn(Object, i32) -> bool>(self.client, 1)(
                        self.client,
                        pipe,
                    );
                    return Err("Steam friends interfaces unavailable".into());
                }
                let um_ptr = method::<GetIfFn>(self.client, 12)(
                    self.client,
                    user_handle,
                    pipe,
                    c"STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001".as_ptr(),
                );
                self.pipe = pipe;
                self.user_handle = user_handle;
                self.steam_user = steam_user;
                self.steam_friends = steam_friends;
                self.steam_utils = steam_utils;
                self.steam_unified_messages = (!um_ptr.is_null()).then_some(um_ptr);
                if !self.engine.is_null() {
                    if self.client_friends.is_some() {
                        let cf = method::<GetIfFn>(self.engine, 13)(
                            self.engine,
                            user_handle,
                            pipe,
                            c"CLIENTFRIENDS_INTERFACE_VERSION001".as_ptr(),
                        );
                        self.client_friends = (!cf.is_null()).then_some(cf);
                    }
                    if self.client_matchmaking.is_some() {
                        let cmm = method::<GetIfFn>(self.engine, 16)(
                            self.engine,
                            user_handle,
                            pipe,
                            c"CLIENTMATCHMAKING_INTERFACE_VERSION001".as_ptr(),
                        );
                        self.client_matchmaking = (!cmm.is_null()).then_some(cmm);
                    }
                }
                let _ = method::<unsafe extern "C" fn(Object, bool) -> bool>(
                    self.steam_friends,
                    64,
                )(self.steam_friends, true);
            }
            for item in replay {
                match item {
                    PendingUnified::RecentMessages { friend_id } => {
                        self.request_recent_messages(friend_id);
                    }
                    PendingUnified::ActiveSessions => {
                        self.request_active_sessions();
                    }
                    PendingUnified::SendMessage { request_id, .. } => {
                        emit_result(request_id, Err("Steam session rotated while sending".into()));
                    }
                    PendingUnified::GetPerFriendPreferences => {
                        self.request_per_friend_preferences();
                    }
                    PendingUnified::SetPerFriendPreferences => {}
                }
            }
            Ok(())
        }

        pub fn capabilities(&self) -> SocialCapabilities {
            let can_set_status = steam_status_dispatch_available(&self.root)
                || (self.client_friends.is_some() && self.cf_slots.set_persona_state.is_some());
            SocialCapabilities {
                can_set_status,
                can_hot_join: self.client_friends.is_some()
                    && (self.cf_slots.notify_lobby_join.is_some()
                        || self.cf_slots.notify_rich_presence_join.is_some()),
                can_invite: (self.client_matchmaking.is_some()
                    && self.cmm_slots.invite_user_to_lobby.is_some())
                    || (self.client_friends.is_some()
                        && self.cf_slots.invite_user_to_game.is_some()),
                can_send_chat: true,
                can_read_rich_presence: self.client_friends.is_some()
                    && self.cf_slots.get_friend_rich_presence.is_some()
                    && self.cf_slots.get_friend_rich_presence_key_count.is_some()
                    && self.cf_slots.get_friend_rich_presence_key_by_index.is_some(),
            }
        }

        pub fn is_logged_on(&self) -> bool {
            unsafe {
                method::<unsafe extern "C" fn(Object) -> bool>(self.steam_user, 1)(self.steam_user)
                    && steam_id_from_user(self.steam_user) == self.self_id
            }
        }

        pub fn emit_ready(&mut self) {
            let me = self.read_self_profile();
            let friends = self.read_all_friends();
            for friend in &friends {
                if let Some(game) = &friend.in_game {
                    self.last_game_fingerprint.insert(
                        friend.steam_id,
                        (
                            game.appid,
                            game.lobby_id.unwrap_or(0),
                            game.connect_string.clone().unwrap_or_default(),
                        ),
                    );
                }
            }
            emit(&SocialEvent::Ready {
                me,
                friends,
                capabilities: self.capabilities(),
            });
            self.request_active_sessions();
            if !self.prefs_loaded {
                self.request_per_friend_preferences();
            }
        }

        pub fn poll_active_sessions(&mut self) {
            if self.steam_unified_messages.is_none()
                || self
                    .pending_unified
                    .values()
                    .any(|p| matches!(p, PendingUnified::ActiveSessions))
            {
                return;
            }
            self.request_active_sessions();
        }

        pub fn refresh_self(&mut self) {
            let me = self.read_self_profile();
            emit(&SocialEvent::SelfUpdated { me });
        }

        pub fn refresh_active_games(&mut self) {
            let count = unsafe {
                method::<unsafe extern "C" fn(Object, i32) -> i32>(self.steam_friends, 3)(
                    self.steam_friends,
                    FRIEND_FLAG_IMMEDIATE,
                )
            };
            let offline_set = self.offline_message_friends();
            for i in 0..count.max(0) {
                let fid = unsafe { friend_by_index(self.steam_friends, i) };
                if fid == 0 {
                    continue;
                }
                let state = self.friend_persona_state(fid);
                if state == PersonaState::Offline {
                    continue;
                }
                let game = self.read_friend_game(fid);
                let fp = game.as_ref().map(|g| {
                    (
                        g.appid,
                        g.lobby_id.unwrap_or(0),
                        g.connect_string.clone().unwrap_or_default(),
                    )
                });
                let prev = self.last_game_fingerprint.get(&fid).cloned();
                if fp != prev {
                    match fp {
                        Some(v) => {
                            self.last_game_fingerprint.insert(fid, v);
                        }
                        None => {
                            self.last_game_fingerprint.remove(&fid);
                        }
                    }
                    let friend = self.read_friend_info(fid, &offline_set);
                    emit(&SocialEvent::FriendUpdated { friend });
                }
            }
        }

        fn offline_message_friends(&self) -> HashSet<u64> {
            let mut set = HashSet::new();
            let (Some(cf), Some(count_slot), Some(get_slot)) = (
                self.client_friends,
                self.cf_slots.get_count_friends_with_offline_messages,
                self.cf_slots.get_friend_with_offline_message,
            ) else {
                return set;
            };
            unsafe {
                let count = method::<unsafe extern "C" fn(Object) -> i32>(cf, count_slot)(cf);
                for i in 0..count.clamp(0, 256) {
                    let acc = method::<unsafe extern "C" fn(Object, i32) -> u32>(cf, get_slot)(cf, i);
                    if acc != 0 {
                        set.insert(STEAM_ID_BASE + u64::from(acc));
                    }
                }
            }
            set
        }

        fn friend_persona_state(&self, steam_id: u64) -> PersonaState {
            let raw = unsafe {
                method::<unsafe extern "C" fn(Object, u64) -> i32>(self.steam_friends, 6)(
                    self.steam_friends,
                    steam_id,
                )
            };
            PersonaState::from_steam_enum(raw)
        }

        fn read_self_profile(&mut self) -> SelfProfile {
            unsafe {
                let name = read_cstr(method::<unsafe extern "C" fn(Object) -> *const c_char>(
                    self.steam_friends,
                    0,
                )(self.steam_friends));
                let state = self.friend_persona_state(self.self_id);
                let avatar_path = self.ensure_avatar(self.self_id);
                let in_game = self.read_friend_game(self.self_id);
                SelfProfile {
                    steam_id: self.self_id,
                    name,
                    state,
                    avatar_path,
                    in_game,
                }
            }
        }

        fn read_all_friends(&mut self) -> Vec<FriendInfo> {
            let count = unsafe {
                method::<unsafe extern "C" fn(Object, i32) -> i32>(self.steam_friends, 3)(
                    self.steam_friends,
                    FRIEND_FLAG_IMMEDIATE,
                )
            };
            let offline_set = self.offline_message_friends();
            let mut friends = Vec::with_capacity(count.max(0) as usize);
            for i in 0..count.max(0) {
                let fid = unsafe { friend_by_index(self.steam_friends, i) };
                if fid == 0 {
                    continue;
                }
                friends.push(self.read_friend_info(fid, &offline_set));
            }
            friends
        }

        fn read_friend_info(
            &mut self,
            steam_id: u64,
            offline_msgs: &HashSet<u64>,
        ) -> FriendInfo {
            let state = self.friend_persona_state(steam_id);
            let name = unsafe {
                read_cstr(
                    method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                        self.steam_friends,
                        7,
                    )(self.steam_friends, steam_id),
                )
            };
            let nickname = unsafe {
                let raw = read_cstr(
                    method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                        self.steam_friends,
                        11,
                    )(self.steam_friends, steam_id),
                );
                (!raw.is_empty()).then_some(raw)
            };
            let in_game = if state != PersonaState::Offline {
                self.read_friend_game(steam_id)
            } else {
                None
            };
            let avatar_path = self.ensure_avatar(steam_id);
            FriendInfo {
                steam_id,
                name,
                nickname,
                state,
                in_game,
                avatar_path,
                unread_count: 0,
                has_offline_messages: offline_msgs.contains(&steam_id),
            }
        }

        fn read_friend_game(&self, steam_id: u64) -> Option<FriendGame> {
            let mut raw = FriendGameInfoRaw::default();
            let playing = unsafe {
                method::<unsafe extern "C" fn(Object, u64, *mut FriendGameInfoRaw) -> bool>(
                    self.steam_friends,
                    8,
                )(self.steam_friends, steam_id, &mut raw)
            };
            if !playing {
                return None;
            }
            let appid = (raw.game_id & 0x00ff_ffff) as u32;
            let lobby_id = (raw.lobby_id != 0).then_some(raw.lobby_id);
            let server_ip = if raw.game_ip != 0 && raw.game_port != 0 {
                let b = raw.game_ip.to_be_bytes();
                Some(format!("{}.{}.{}.{}:{}", b[0], b[1], b[2], b[3], raw.game_port))
            } else {
                None
            };
            let (connect_string, rich_presence_status, party_size) =
                self.read_rich_presence(appid, steam_id);
            let extra_info = self.read_game_extra_info(steam_id);
            Some(FriendGame {
                appid,
                game_name: None,
                lobby_id,
                server_ip,
                connect_string,
                rich_presence_status,
                party_size,
                extra_info,
            })
        }

        fn read_game_extra_info(&self, steam_id: u64) -> Option<String> {
            let (Some(cf), Some(slot)) = (
                self.client_friends,
                self.cf_slots.get_friend_game_extra_info,
            ) else {
                return None;
            };
            let text = unsafe {
                read_cstr(method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                    cf, slot,
                )(cf, steam_id))
            };
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }

        fn read_rich_presence(
            &self,
            appid: u32,
            steam_id: u64,
        ) -> (Option<String>, Option<String>, Option<u32>) {
            let (Some(cf), Some(get_slot), Some(cnt_slot), Some(key_slot)) = (
                self.client_friends,
                self.cf_slots.get_friend_rich_presence,
                self.cf_slots.get_friend_rich_presence_key_count,
                self.cf_slots.get_friend_rich_presence_key_by_index,
            ) else {
                return (None, None, None);
            };
            if appid == 0 {
                return (None, None, None);
            }
            let mut map = HashMap::<String, String>::new();
            unsafe {
                let count =
                    method::<unsafe extern "C" fn(Object, u32, u64) -> i32>(cf, cnt_slot)(
                        cf, appid, steam_id,
                    );
                if count <= 0 {
                    if let Some(req_slot) = self.cf_slots.request_friend_rich_presence {
                        method::<unsafe extern "C" fn(Object, u32, u64)>(cf, req_slot)(
                            cf, appid, steam_id,
                        );
                    }
                    return (None, None, None);
                }
                for i in 0..count.min(32) {
                    let key_ptr =
                        method::<unsafe extern "C" fn(Object, u32, u64, i32) -> *const c_char>(
                            cf, key_slot,
                        )(cf, appid, steam_id, i);
                    if key_ptr.is_null() {
                        continue;
                    }
                    let key = read_cstr(key_ptr);
                    if key.is_empty() {
                        continue;
                    }
                    let val_ptr = method::<
                        unsafe extern "C" fn(Object, u32, u64, *const c_char) -> *const c_char,
                    >(cf, get_slot)(cf, appid, steam_id, key_ptr);
                    let val = read_cstr(val_ptr);
                    if !val.is_empty() {
                        map.insert(key, val);
                    }
                }
            }
            let connect = map.get("connect").cloned();
            let party_size = map
                .get("steam_player_group_size")
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|&n| n > 1);
            let status = map
                .get("status")
                .or_else(|| map.get("steam_display"))
                .and_then(|raw| humanize_rich_presence(raw));
            (connect, status, party_size)
        }

        fn ensure_avatar(&mut self, steam_id: u64) -> Option<PathBuf> {
            let handle = unsafe {
                method::<unsafe extern "C" fn(Object, u64) -> i32>(self.steam_friends, 35)(
                    self.steam_friends,
                    steam_id,
                )
            };
            if handle <= 0 {
                return self.avatar_cache.get(&steam_id).map(|(_, p)| p.clone());
            }
            if let Some((cached_handle, path)) = self.avatar_cache.get(&steam_id)
                && *cached_handle == handle
                && path.is_file()
            {
                return Some(path.clone());
            }
            let mut width = 0u32;
            let mut height = 0u32;
            let ok = unsafe {
                method::<unsafe extern "C" fn(Object, i32, *mut u32, *mut u32) -> bool>(
                    self.steam_utils,
                    5,
                )(self.steam_utils, handle, &mut width, &mut height)
            };
            if !ok || width == 0 || height == 0 || width > 512 || height > 512 {
                return None;
            }
            let len = (width as usize) * (height as usize) * 4;
            let mut rgba = vec![0u8; len];
            let got = unsafe {
                method::<unsafe extern "C" fn(Object, i32, *mut u8, i32) -> bool>(
                    self.steam_utils,
                    6,
                )(self.steam_utils, handle, rgba.as_mut_ptr(), len as i32)
            };
            if !got {
                return None;
            }
            let png = encode_rgba_png(width, height, &rgba);
            let path = self.avatar_dir.join(format!("{steam_id}.png"));
            if fs::write(&path, png).is_ok() {
                self.avatar_cache.insert(steam_id, (handle, path.clone()));
                Some(path)
            } else {
                None
            }
        }

        pub fn pump_callbacks(&mut self) -> bool {
            let mut msg = CallbackMsg {
                h_steam_user: 0,
                i_callback: 0,
                pub_param: std::ptr::null(),
                cub_param: 0,
            };
            let mut processed = 0usize;
            while processed < 64 && unsafe { (self.b_get_callback)(self.pipe, &mut msg) } {
                processed += 1;
                let cb_id = msg.i_callback;
                let payload = if !msg.pub_param.is_null() && msg.cub_param > 0 {
                    unsafe {
                        std::slice::from_raw_parts(msg.pub_param, msg.cub_param as usize).to_vec()
                    }
                } else {
                    Vec::new()
                };
                unsafe { (self.free_last_callback)(self.pipe) };
                self.dispatch_callback(cb_id, &payload);
            }
            true
        }

        fn dispatch_callback(&mut self, cb_id: i32, payload: &[u8]) {
            match cb_id {
                CB_PERSONA_STATE_CHANGE | CB_AVATAR_IMAGE_LOADED | CB_FRIEND_RICH_PRESENCE_UPDATE => {
                    if payload.len() >= 8 {
                        let steam_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                        if steam_id == self.self_id {
                            self.refresh_self();
                        } else if steam_id != 0 {
                            let offline_set = self.offline_message_friends();
                            let friend = self.read_friend_info(steam_id, &offline_set);
                            emit(&SocialEvent::FriendUpdated { friend });
                        }
                    }
                }
                CB_GAME_CONNECTED_FRIEND_CHAT_MSG => {
                    if payload.len() >= 12 {
                        let friend_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                        let message_id = i32::from_le_bytes(payload[8..12].try_into().unwrap());
                        self.handle_incoming_friend_message(friend_id, message_id);
                    }
                }
                CB_LOBBY_INVITE => {
                    if payload.len() >= 24 {
                        let friend_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                        let lobby_id = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                        let game_id = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                        let appid = (game_id & 0x00ff_ffff) as u32;
                        let friend_name = unsafe {
                            read_cstr(
                                method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                                    self.steam_friends,
                                    7,
                                )(self.steam_friends, friend_id),
                            )
                        };
                        let now = crate::util::unix_now();
                        emit(&SocialEvent::InviteReceived {
                            invite: GameInvite {
                                id: format!("lobby:{friend_id}:{lobby_id}:{now}"),
                                friend_id,
                                friend_name,
                                appid,
                                game_name: None,
                                lobby_id: (lobby_id != 0).then_some(lobby_id),
                                connect_string: None,
                                server_addr: None,
                                received_at: now,
                            },
                        });
                    }
                }
                CB_UNIFIED_MESSAGES_SEND_METHOD_RESULT => {
                    if payload.len() >= 24 {
                        let handle = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                        let eresult = u32::from_le_bytes(payload[16..20].try_into().unwrap());
                        let response_size = u32::from_le_bytes(payload[20..24].try_into().unwrap());
                        self.handle_unified_response(handle, eresult, response_size);
                    }
                }
                _ => {}
            }
        }

        fn send_unified_method(
            &mut self,
            method_name: &CStr,
            body: &[u8],
            pending: PendingUnified,
        ) {
            let Some(um) = self.steam_unified_messages else {
                return;
            };
            let ctx = self.next_unified_ctx;
            self.next_unified_ctx += 1;
            let handle = unsafe {
                method::<unsafe extern "C" fn(Object, *const c_char, *const u8, u32, u64) -> u64>(
                    um, 0,
                )(um, method_name.as_ptr(), body.as_ptr(), body.len() as u32, ctx)
            };
            if handle != 0 {
                self.pending_unified.insert(handle, pending);
            }
        }

        fn request_recent_messages(&mut self, friend_id: u64) {
            let req = GetRecentMessagesRequest {
                steamid1: Some(self.self_id),
                steamid2: Some(friend_id),
                count: Some(100),
                most_recent_conversation: Some(false),
                bbcode_format: Some(true),
            };
            self.send_unified_method(
                c"FriendMessages.GetRecentMessages#1",
                &req.encode_to_vec(),
                PendingUnified::RecentMessages { friend_id },
            );
        }

        fn request_active_sessions(&mut self) {
            let req = GetActiveMessageSessionsRequest {
                only_sessions_with_messages: Some(true),
            };
            self.send_unified_method(
                c"FriendMessages.GetActiveMessageSessions#1",
                &req.encode_to_vec(),
                PendingUnified::ActiveSessions,
            );
        }

        fn request_per_friend_preferences(&mut self) {
            self.send_unified_method(
                c"Player.GetPerFriendPreferences#1",
                &[],
                PendingUnified::GetPerFriendPreferences,
            );
        }

        fn muted_restore_path(&self) -> PathBuf {
            self.avatar_dir.join("muted_friend_restore.json")
        }

        fn send_per_friend_preferences(&mut self, prefs: &PerFriendPreferencesProto) {
            let req = SetPerFriendPreferencesRequest {
                preferences: Some(prefs.clone()),
            };
            self.send_unified_method(
                c"Player.SetPerFriendPreferences#1",
                &req.encode_to_vec(),
                PendingUnified::SetPerFriendPreferences,
            );
        }

        fn apply_active_chat_mute(&mut self, friend_id: Option<u64>) {
            self.desired_active_chat = friend_id;
            if self.steam_unified_messages.is_none() || !self.prefs_loaded {
                return;
            }
            if self.muted_friend.as_ref().map(|(id, _)| *id) == friend_id {
                return;
            }
            if let Some((_old_id, orig)) = self.muted_friend.take() {
                self.send_per_friend_preferences(&orig);
                let _ = fs::remove_file(self.muted_restore_path());
            }
            let Some(fid) = friend_id else {
                return;
            };
            let accountid = fid.saturating_sub(STEAM_ID_BASE) as u32;
            if accountid == 0 {
                return;
            }
            let orig = self
                .per_friend_prefs
                .get(&accountid)
                .cloned()
                .unwrap_or_else(|| PerFriendPreferencesProto {
                    accountid: Some(accountid),
                    nickname: None,
                    notifications_showingame: Some(0),
                    notifications_showonline: Some(0),
                    notifications_showmessages: Some(0),
                    sounds_showingame: Some(0),
                    sounds_showonline: Some(0),
                    sounds_showmessages: Some(0),
                    notifications_sendmobile: Some(0),
                });
            if orig.notifications_showmessages == Some(NOTIF_SETTING_NEVER)
                && orig.sounds_showmessages == Some(NOTIF_SETTING_NEVER)
            {
                return;
            }
            if let Ok(bytes) = serde_json::to_vec(&orig) {
                let _ = fs::write(self.muted_restore_path(), bytes);
            }
            let mut muted = orig.clone();
            muted.accountid = Some(accountid);
            muted.notifications_showmessages = Some(NOTIF_SETTING_NEVER);
            muted.sounds_showmessages = Some(NOTIF_SETTING_NEVER);
            self.send_per_friend_preferences(&muted);
            self.muted_friend = Some((fid, orig));
        }

        pub fn restore_muted_friend_sync(&mut self) {
            self.desired_active_chat = None;
            let Some((_old_id, orig)) = self.muted_friend.take() else {
                return;
            };
            self.send_per_friend_preferences(&orig);
            let _ = fs::remove_file(self.muted_restore_path());
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(500)
                && self
                    .pending_unified
                    .values()
                    .any(|p| matches!(p, PendingUnified::SetPerFriendPreferences))
            {
                let _ = self.pump_callbacks();
                thread::sleep(Duration::from_millis(25));
            }
        }

        fn ack_friend_messages(&self, friend_id: u64, timestamp: u64) {
            let Some(um) = self.steam_unified_messages else {
                return;
            };
            let notif = AckMessageNotification {
                steamid_partner: Some(friend_id),
                timestamp: Some(timestamp.min(u64::from(u32::MAX)) as u32),
            };
            let body = notif.encode_to_vec();
            unsafe {
                let _ = method::<unsafe extern "C" fn(Object, *const c_char, *const u8, u32) -> bool>(
                    um, 4,
                )(
                    um,
                    c"FriendMessages.AckMessage#1".as_ptr(),
                    body.as_ptr(),
                    body.len() as u32,
                );
            }
        }

        fn handle_unified_response(&mut self, handle: u64, eresult: u32, response_size: u32) {
            let Some(um) = self.steam_unified_messages else {
                if let Some(PendingUnified::SendMessage { request_id, .. }) =
                    self.pending_unified.remove(&handle)
                {
                    emit_result(request_id, Err("Steam messaging interface unavailable".into()));
                }
                return;
            };
            let pending = self.pending_unified.remove(&handle);
            let mut raw = Vec::new();
            let mut ok_data = eresult == 1;
            if ok_data && response_size > 0 && response_size <= 4 * 1024 * 1024 {
                raw.resize(response_size as usize, 0);
                ok_data = unsafe {
                    method::<unsafe extern "C" fn(Object, u64, *mut u8, u32, bool) -> bool>(um, 2)(
                        um,
                        handle,
                        raw.as_mut_ptr(),
                        response_size,
                        true,
                    )
                };
            } else {
                unsafe {
                    let _ = method::<unsafe extern "C" fn(Object, u64) -> bool>(um, 3)(um, handle);
                }
            }
            let Some(pending) = pending else {
                return;
            };
            if !ok_data {
                if let PendingUnified::SendMessage { request_id, .. } = pending {
                    emit_result(
                        request_id,
                        Err(format!("Steam could not deliver this message (code {eresult})")),
                    );
                }
                return;
            }
            match pending {
                PendingUnified::SendMessage {
                    request_id,
                    friend_id,
                } => {
                    let ts = SendFriendMessageResponse::decode(raw.as_slice())
                        .ok()
                        .and_then(|r| r.server_timestamp)
                        .filter(|&t| t > 0)
                        .map(u64::from);
                    if let Some(server_ts) = ts {
                        let entry = self.session_state.entry(friend_id).or_insert((0, 0));
                        if server_ts > entry.0 {
                            entry.0 = server_ts;
                        }
                    }
                    emit_result_with_ts(request_id, Ok(ts));
                }
                PendingUnified::RecentMessages { friend_id } => {
                    let Ok(resp) = GetRecentMessagesResponse::decode(raw.as_slice()) else {
                        return;
                    };
                    if resp.messages.is_empty() {
                        return;
                    }
                    let friend_name = unsafe {
                        read_cstr(
                            method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                                self.steam_friends,
                                7,
                            )(self.steam_friends, friend_id),
                        )
                    };
                    let mut items = resp.messages;
                    items.sort_by_key(|m| (m.timestamp.unwrap_or(0), m.ordinal.unwrap_or(0)));
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let raw_text = item.message.unwrap_or_default();
                        if raw_text.trim().is_empty() {
                            continue;
                        }
                        let account_id = item.accountid.unwrap_or(0);
                        let sender_id = if account_id != 0 {
                            STEAM_ID_BASE + u64::from(account_id)
                        } else {
                            friend_id
                        };
                        let outgoing = sender_id == self.self_id;
                        let ts = u64::from(item.timestamp.unwrap_or(0));
                        let invite =
                            parse_invite_from_text(&raw_text, friend_id, &friend_name, None, false, ts);
                        let cleaned = clean_steam_bbcode(&raw_text);
                        let text = if cleaned.is_empty() {
                            if invite.is_some() {
                                if outgoing {
                                    "Invited to play".into()
                                } else {
                                    "Invited you to play".into()
                                }
                            } else {
                                continue;
                            }
                        } else {
                            cleaned
                        };
                        let id = self.next_msg_id;
                        self.next_msg_id += 1;
                        out.push(ChatMessage {
                            id,
                            friend_id,
                            sender_id,
                            outgoing,
                            text,
                            timestamp: ts,
                            invite,
                        });
                    }
                    if !out.is_empty() {
                        emit(&SocialEvent::ChatHistory {
                            friend_id,
                            messages: out,
                        });
                    }
                }
                PendingUnified::ActiveSessions => {
                    let Ok(resp) = GetActiveMessageSessionsResponse::decode(raw.as_slice()) else {
                        return;
                    };
                    let sessions: Vec<ActiveChatSession> = resp
                        .message_sessions
                        .into_iter()
                        .filter_map(|s| {
                            let acc = s.accountid_friend?;
                            if acc == 0 {
                                return None;
                            }
                            Some(ActiveChatSession {
                                friend_id: STEAM_ID_BASE + u64::from(acc),
                                last_message: u64::from(s.last_message.unwrap_or(0)),
                                last_view: u64::from(s.last_view.unwrap_or(0)),
                                unread_count: s.unread_message_count.unwrap_or(0),
                            })
                        })
                        .collect();
                    let was_init = self.sessions_initialized;
                    self.sessions_initialized = true;
                    let mut updated_friends = Vec::new();
                    for session in &sessions {
                        let prev = self
                            .session_state
                            .insert(session.friend_id, (session.last_message, session.unread_count));
                        let (prev_ts, prev_unread) = prev.unwrap_or((0, 0));
                        if was_init
                            && (session.last_message > prev_ts || session.unread_count > prev_unread)
                        {
                            updated_friends.push(session.friend_id);
                        }
                    }
                    if !sessions.is_empty() {
                        emit(&SocialEvent::ActiveSessions { sessions });
                    }
                    for fid in updated_friends {
                        self.request_recent_messages(fid);
                    }
                }
                PendingUnified::GetPerFriendPreferences => {
                    if let Ok(resp) = GetPerFriendPreferencesResponse::decode(raw.as_slice()) {
                        self.per_friend_prefs.clear();
                        for pref in resp.preferences {
                            if let Some(acc) = pref.accountid
                                && acc != 0
                            {
                                self.per_friend_prefs.insert(acc, pref);
                            }
                        }
                    }
                    self.prefs_loaded = true;
                    let restore_path = self.muted_restore_path();
                    if let Ok(bytes) = fs::read(&restore_path)
                        && let Ok(saved) = serde_json::from_slice::<PerFriendPreferencesProto>(&bytes)
                    {
                        if let Some(acc) = saved.accountid {
                            self.per_friend_prefs.insert(acc, saved.clone());
                        }
                        self.send_per_friend_preferences(&saved);
                        let _ = fs::remove_file(&restore_path);
                    }
                    if let Some(fid) = self.desired_active_chat {
                        self.apply_active_chat_mute(Some(fid));
                    }
                }
                PendingUnified::SetPerFriendPreferences => {}
            }
        }

        fn handle_incoming_friend_message(&mut self, friend_id: u64, message_id: i32) {
            let mut buf = [0u8; 4096];
            let mut entry_type = 0i32;
            let len = unsafe {
                method::<unsafe extern "C" fn(Object, u64, i32, *mut u8, i32, *mut i32) -> i32>(
                    self.steam_friends,
                    66,
                )(
                    self.steam_friends,
                    friend_id,
                    message_id,
                    buf.as_mut_ptr(),
                    buf.len() as i32,
                    &mut entry_type,
                )
            };
            if len <= 0 {
                return;
            }
            let slice = &buf[..(len as usize).min(buf.len())];
            let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
            let text = String::from_utf8_lossy(&slice[..end]).into_owned();
            if text.is_empty() {
                return;
            }
            let now = crate::util::unix_now();
            let friend_name = unsafe {
                read_cstr(
                    method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                        self.steam_friends,
                        7,
                    )(self.steam_friends, friend_id),
                )
            };
            let is_invite_type = entry_type == 4;
            let friend_game = self.read_friend_game(friend_id);
            let parsed_invite = parse_invite_from_text(
                &text,
                friend_id,
                &friend_name,
                friend_game.as_ref(),
                is_invite_type,
                now,
            );
            if let Some(invite) = &parsed_invite {
                emit(&SocialEvent::InviteReceived {
                    invite: invite.clone(),
                });
            }
            if entry_type == 1 || entry_type == 3 || is_invite_type {
                let cleaned = clean_steam_bbcode(&text);
                let display_text = if cleaned.is_empty() && parsed_invite.is_some() {
                    "Invited you to play".into()
                } else if cleaned.is_empty() {
                    text
                } else {
                    cleaned
                };
                let id = self.next_msg_id;
                self.next_msg_id += 1;
                emit(&SocialEvent::MessageReceived {
                    message: ChatMessage {
                        id,
                        friend_id,
                        sender_id: friend_id,
                        outgoing: false,
                        text: display_text,
                        timestamp: now,
                        invite: parsed_invite,
                    },
                });
            }
        }

        pub fn handle_command(&mut self, cmd: SocialCommand) {
            match cmd {
                SocialCommand::Refresh => self.emit_ready(),
                SocialCommand::SetPersonaState { request_id, state } => {
                    let res = self.set_persona_state(state);
                    self.refresh_self();
                    emit_result(request_id, res);
                }
                SocialCommand::SendMessage {
                    request_id,
                    friend_id,
                    text,
                } => {
                    if self.steam_unified_messages.is_some() {
                        let req = SendFriendMessageRequest {
                            steamid: Some(friend_id),
                            chat_entry_type: Some(1),
                            message: Some(text),
                            contains_bbcode: Some(false),
                            echo_to_sender: Some(false),
                        };
                        self.send_unified_method(
                            c"FriendMessages.SendMessage#1",
                            &req.encode_to_vec(),
                            PendingUnified::SendMessage {
                                request_id,
                                friend_id,
                            },
                        );
                    } else {
                        let res = self.send_message(friend_id, &text);
                        emit_result(request_id, res);
                    }
                }
                SocialCommand::LoadHistory { friend_id } => {
                    if self.steam_unified_messages.is_some() {
                        self.request_recent_messages(friend_id);
                    } else {
                        let messages = self.read_cached_chat_history(friend_id);
                        if !messages.is_empty() {
                            emit(&SocialEvent::ChatHistory {
                                friend_id,
                                messages,
                            });
                        }
                    }
                }
                SocialCommand::ClearUnread {
                    friend_id,
                    ack_timestamp,
                } => {
                    if let (Some(cf), Some(slot)) = (
                        self.client_friends,
                        self.cf_slots.clear_friend_has_offline_message,
                    ) {
                        unsafe {
                            method::<unsafe extern "C" fn(Object, u32)>(cf, slot)(
                                cf,
                                friend_id.saturating_sub(STEAM_ID_BASE) as u32,
                            );
                        }
                    }
                    if let Some(ts) = ack_timestamp {
                        self.ack_friend_messages(friend_id, ts);
                    }
                }
                SocialCommand::SetActiveChat { friend_id } => {
                    self.apply_active_chat_mute(friend_id);
                }
                SocialCommand::NotifyLobbyJoin {
                    request_id,
                    appid,
                    lobby_id,
                    friend_id,
                } => {
                    let res = self.notify_lobby_join(appid, lobby_id, friend_id);
                    emit_result(request_id, res);
                }
                SocialCommand::NotifyRichPresenceJoin {
                    request_id,
                    appid,
                    friend_id,
                    connect,
                } => {
                    let res = self.notify_rich_presence_join(appid, friend_id, &connect);
                    emit_result(request_id, res);
                }
                SocialCommand::NotifyGameServerChange {
                    request_id,
                    server,
                    password,
                } => {
                    let res = self.notify_game_server_change(&server, &password);
                    emit_result(request_id, res);
                }
                SocialCommand::InviteFriend {
                    request_id,
                    friend_id,
                    appid,
                    lobby_id,
                    connect,
                } => {
                    let res = self.invite_friend(friend_id, appid, lobby_id, connect.as_deref());
                    emit_result(request_id, res);
                }
                SocialCommand::Shutdown => {}
            }
        }

        fn set_persona_state(&mut self, state: PersonaState) -> Result<(), String> {
            let Some(slug) = state.steam_status_slug() else {
                return Err("Unsupported Steam status".into());
            };
            let dispatched = dispatch_steam_status(&self.root, slug)?;
            if dispatched {
                for _ in 0..8 {
                    thread::sleep(Duration::from_millis(100));
                    let _ = self.pump_callbacks();
                    let cur = self.friend_persona_state(self.self_id);
                    if cur == state
                        || (state == PersonaState::Invisible && cur == PersonaState::Offline)
                    {
                        break;
                    }
                }
                return Ok(());
            }
            let (Some(cf), Some(slot)) = (self.client_friends, self.cf_slots.set_persona_state)
            else {
                return Err("Changing Steam status is unavailable on this client build".into());
            };
            unsafe {
                method::<unsafe extern "C" fn(Object, i32)>(cf, slot)(cf, state.to_steam_enum());
            }
            Ok(())
        }

        fn send_message(&self, friend_id: u64, text: &str) -> Result<(), String> {
            let cstr = CString::new(text).map_err(|_| "Message contains null byte".to_owned())?;
            if let (Some(cf), Some(slot)) = (self.client_friends, self.cf_slots.send_msg_to_friend)
            {
                let sent = unsafe {
                    method::<unsafe extern "C" fn(Object, u64, i32, *const c_char) -> bool>(
                        cf, slot,
                    )(cf, friend_id, 1, cstr.as_ptr())
                };
                if sent {
                    return Ok(());
                }
            }
            let sent = unsafe {
                method::<unsafe extern "C" fn(Object, u64, *const c_char) -> bool>(
                    self.steam_friends,
                    65,
                )(self.steam_friends, friend_id, cstr.as_ptr())
            };
            if sent {
                Ok(())
            } else {
                Err("Steam could not deliver this message".into())
            }
        }

        fn read_cached_chat_history(&mut self, friend_id: u64) -> Vec<ChatMessage> {
            let (Some(cf), Some(cnt_slot), Some(get_slot)) = (
                self.client_friends,
                self.cf_slots.get_chat_messages_count,
                self.cf_slots.get_chat_message,
            ) else {
                return Vec::new();
            };
            let count = unsafe {
                method::<unsafe extern "C" fn(Object, u64) -> i32>(cf, cnt_slot)(cf, friend_id)
            };
            if count <= 0 {
                return Vec::new();
            }
            let start = (count - 80).max(0);
            let mut out = Vec::new();
            let mut buf = [0u8; 4096];
            let friend_name = unsafe {
                read_cstr(
                    method::<unsafe extern "C" fn(Object, u64) -> *const c_char>(
                        self.steam_friends,
                        7,
                    )(self.steam_friends, friend_id),
                )
            };
            for idx in start..count {
                let mut entry_type = 0i32;
                let mut chatter = 0u64;
                let mut rtime = 0u32;
                let len = unsafe {
                    method::<
                        unsafe extern "C" fn(
                            Object,
                            u64,
                            i32,
                            *mut u8,
                            i32,
                            *mut i32,
                            *mut u64,
                            *mut u32,
                        ) -> i32,
                    >(cf, get_slot)(
                        cf,
                        friend_id,
                        idx,
                        buf.as_mut_ptr(),
                        buf.len() as i32,
                        &mut entry_type,
                        &mut chatter,
                        &mut rtime,
                    )
                };
                if len <= 0 || !matches!(entry_type, 1 | 3 | 4) {
                    continue;
                }
                let slice = &buf[..(len as usize).min(buf.len())];
                let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                let raw_text = String::from_utf8_lossy(&slice[..end]).into_owned();
                if raw_text.trim().is_empty() {
                    continue;
                }
                let outgoing = chatter == self.self_id;
                let ts = u64::from(rtime);
                let invite =
                    parse_invite_from_text(&raw_text, friend_id, &friend_name, None, entry_type == 4, ts);
                let cleaned = clean_steam_bbcode(&raw_text);
                let text = if cleaned.is_empty() {
                    if invite.is_some() {
                        if outgoing {
                            "Invited to play".into()
                        } else {
                            "Invited you to play".into()
                        }
                    } else {
                        continue;
                    }
                } else {
                    cleaned
                };
                let id = self.next_msg_id;
                self.next_msg_id += 1;
                out.push(ChatMessage {
                    id,
                    friend_id,
                    sender_id: chatter,
                    outgoing,
                    text,
                    timestamp: ts,
                    invite,
                });
            }
            out
        }

        fn notify_lobby_join(
            &self,
            appid: u32,
            lobby_id: u64,
            friend_id: u64,
        ) -> Result<(), String> {
            let (Some(cf), Some(slot)) = (self.client_friends, self.cf_slots.notify_lobby_join)
            else {
                return Err("In-game lobby join notification unavailable on this Steam build".into());
            };
            let ok = unsafe {
                method::<unsafe extern "C" fn(Object, u32, u64, u64) -> bool>(cf, slot)(
                    cf, appid, lobby_id, friend_id,
                )
            };
            if ok {
                Ok(())
            } else {
                Err("Steam rejected the lobby join notification".into())
            }
        }

        fn notify_rich_presence_join(
            &self,
            appid: u32,
            friend_id: u64,
            connect: &str,
        ) -> Result<(), String> {
            let (Some(cf), Some(slot)) = (
                self.client_friends,
                self.cf_slots.notify_rich_presence_join,
            ) else {
                return Err(
                    "In-game rich presence join notification unavailable on this Steam build".into(),
                );
            };
            let cstr = CString::new(connect).map_err(|_| "Invalid connect string".to_owned())?;
            let ok = unsafe {
                method::<unsafe extern "C" fn(Object, u32, u64, *const c_char) -> bool>(cf, slot)(
                    cf,
                    appid,
                    friend_id,
                    cstr.as_ptr(),
                )
            };
            if ok {
                Ok(())
            } else {
                Err("Steam rejected the rich presence join notification".into())
            }
        }

        fn notify_game_server_change(&self, server: &str, password: &str) -> Result<(), String> {
            let (Some(cf), Some(slot)) = (
                self.client_friends,
                self.cf_slots.notify_game_server_change,
            ) else {
                return Err("In-game server change unavailable on this Steam build".into());
            };
            let srv = CString::new(server).map_err(|_| "Invalid server address".to_owned())?;
            let pwd = CString::new(password).map_err(|_| "Invalid password".to_owned())?;
            unsafe {
                method::<unsafe extern "C" fn(Object, *const c_char, *const c_char)>(cf, slot)(
                    cf,
                    srv.as_ptr(),
                    pwd.as_ptr(),
                );
            }
            Ok(())
        }

        fn invite_friend(
            &self,
            friend_id: u64,
            appid: u32,
            lobby_id: Option<u64>,
            connect: Option<&str>,
        ) -> Result<(), String> {
            if let Some(lobby) = lobby_id
                && let (Some(cmm), Some(slot)) = (
                    self.client_matchmaking,
                    self.cmm_slots.invite_user_to_lobby,
                )
            {
                let ok = unsafe {
                    method::<unsafe extern "C" fn(Object, u64, u64) -> bool>(cmm, slot)(
                        cmm, lobby, friend_id,
                    )
                };
                if ok {
                    return Ok(());
                }
            }
            if let Some(connect) = connect
                && let (Some(cf), Some(slot)) =
                    (self.client_friends, self.cf_slots.invite_user_to_game)
            {
                let cstr =
                    CString::new(connect).map_err(|_| "Invalid invite connect string".to_owned())?;
                let ok = unsafe {
                    method::<unsafe extern "C" fn(Object, u32, u64, *const c_char) -> bool>(
                        cf, slot,
                    )(cf, appid, friend_id, cstr.as_ptr())
                };
                if ok {
                    return Ok(());
                }
            }
            Err("No joinable Steam lobby or connect string is active for your current game".into())
        }
    }
}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
use native::NativeBridge;

fn emit_result(request_id: u64, res: Result<(), String>) {
    emit_result_with_ts(request_id, res.map(|()| None));
}

fn emit_result_with_ts(request_id: u64, res: Result<Option<u64>, String>) {
    match res {
        Ok(timestamp) => emit(&SocialEvent::ActionResult {
            request_id,
            ok: true,
            error: None,
            timestamp,
        }),
        Err(error) => emit(&SocialEvent::ActionResult {
            request_id,
            ok: false,
            error: Some(error),
            timestamp: None,
        }),
    }
}

#[cfg(target_os = "linux")]
fn steam_pipe_path(root: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(p) = root.parent().and_then(Path::parent).and_then(Path::parent) {
        candidates.push(p.join(".steam/steam.pipe"));
    }
    if let Some(p) = root.parent() {
        candidates.push(p.join("steam.pipe"));
    }
    candidates.into_iter().find(|p| p.exists())
}

#[cfg(target_os = "linux")]
fn steam_status_dispatch_available(root: &Path) -> bool {
    steam_pipe_path(root).is_some()
}

#[cfg(target_os = "linux")]
fn dispatch_steam_status(root: &Path, slug: &str) -> Result<bool, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let Some(pipe_path) = steam_pipe_path(root) else {
        return Ok(false);
    };
    let mut file = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe_path)
        .map_err(|_| "Steam status pipe is unavailable".to_owned())?;
    let cmd = format!("'steam' 'steam://friends/status/{slug}'\n");
    file.write_all(cmd.as_bytes())
        .map_err(|_| "Failed to send status update to Steam".to_owned())?;
    Ok(true)
}

#[cfg(windows)]
fn steam_status_dispatch_available(root: &Path) -> bool {
    root.join("steam.exe").is_file()
}

#[cfg(windows)]
fn dispatch_steam_status(root: &Path, slug: &str) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    let exe = root.join("steam.exe");
    if !exe.is_file() {
        return Ok(false);
    }
    std::process::Command::new(exe)
        .args(["-ifrunning", "-silent", &format!("steam://friends/status/{slug}")])
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|_| "Failed to send status update to Steam".to_owned())?;
    Ok(true)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn steam_status_dispatch_available(_root: &Path) -> bool {
    false
}

#[cfg(not(any(target_os = "linux", windows)))]
fn dispatch_steam_status(_root: &Path, _slug: &str) -> Result<bool, String> {
    Ok(false)
}

pub(crate) fn humanize_rich_presence(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.starts_with('#') {
        return Some(trimmed.to_owned());
    }
    let token = trimmed.trim_start_matches('#');
    let stripped = token
        .strip_prefix("Steam_Citadel_RP_")
        .or_else(|| token.strip_prefix("Steam_Citadel_"))
        .or_else(|| token.strip_prefix("Steam_RP_"))
        .or_else(|| token.strip_prefix("DOTA_RP_"))
        .or_else(|| token.strip_prefix("Status_"))
        .or_else(|| token.strip_prefix("RP_"))
        .unwrap_or(token);
    let mut words = Vec::new();
    for part in stripped.split('_').filter(|p| !p.is_empty()) {
        if part.eq_ignore_ascii_case("init") {
            return None;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            let mut word = String::new();
            word.extend(first.to_uppercase());
            let rest: String = chars.collect();
            if rest.chars().all(|c| c.is_ascii_uppercase()) {
                word.push_str(&rest.to_lowercase());
            } else {
                word.push_str(&rest);
            }
            words.push(word);
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

pub(crate) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = width as usize * 4;
    let mut raw = Vec::with_capacity(height as usize * (stride + 1));
    for row in 0..height as usize {
        raw.push(0);
        let start = row * stride;
        raw.extend_from_slice(&rgba[start..start + stride]);
    }
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk_len = (raw.len() - offset).min(65535);
        let is_last = offset + chunk_len == raw.len();
        zlib.push(if is_last { 0x01 } else { 0x00 });
        let len_u16 = chunk_len as u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk_len]);
        offset += chunk_len;
    }
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 96);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 6;
    write_png_chunk(&mut out, *b"IHDR", &ihdr);
    write_png_chunk(&mut out, *b"IDAT", &zlib);
    write_png_chunk(&mut out, *b"IEND", &[]);
    out
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc = 0xffff_ffffu32;
    for &byte in kind.iter().chain(data.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_rgba_png_header_and_chunks() {
        let pixels = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let png = encode_rgba_png(2, 2, &pixels);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.windows(4).any(|w| w == b"IHDR"));
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.windows(4).any(|w| w == b"IEND"));
    }

    #[test]
    fn humanizes_localization_rich_presence_tokens() {
        assert_eq!(
            humanize_rich_presence("In Lobby - Dust II").as_deref(),
            Some("In Lobby - Dust II")
        );
        assert_eq!(
            humanize_rich_presence("#Steam_Citadel_RP_StreetBrawl").as_deref(),
            Some("StreetBrawl")
        );
        assert_eq!(humanize_rich_presence("#DOTA_RP_INIT"), None);
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    #[test]
    fn native_social_bridge_enumerates_friends_avatars_and_handles_commands() {
        use std::process::Command;
        let dir = tempfile::tempdir().unwrap();
        let avatar_dir = dir.path().join("avatars");
        fs::create_dir_all(&avatar_dir).unwrap();
        let lib_path = if cfg!(windows) {
            dir.path().join("steamclient64.dll")
        } else {
            fs::create_dir_all(dir.path().join("linux64")).unwrap();
            dir.path().join("linux64/steamclient.so")
        };
        let status = Command::new("cc")
            .args(["-shared", "-fPIC", "-o"])
            .arg(&lib_path)
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/steamsocial.c"))
            .status()
            .unwrap();
        assert!(status.success());

        let mut bridge = NativeBridge::connect(dir.path(), &avatar_dir).unwrap();
        assert!(bridge.is_logged_on());
        let caps = bridge.capabilities();
        assert!(caps.can_send_chat);
        assert!(caps.can_set_status);
        assert!(caps.can_hot_join);
        assert!(caps.can_invite);
        assert!(caps.can_read_rich_presence);
        bridge.emit_ready();
        bridge.rotate_pipe().unwrap();
        assert!(bridge.is_logged_on());
        bridge.handle_command(SocialCommand::SetPersonaState {
            request_id: 1,
            state: PersonaState::Away,
        });
        bridge.handle_command(SocialCommand::SendMessage {
            request_id: 2,
            friend_id: 76561198000000001,
            text: "Ready up!".into(),
        });
        bridge.handle_command(SocialCommand::NotifyLobbyJoin {
            request_id: 3,
            appid: 730,
            lobby_id: 109775241000123456,
            friend_id: 76561198000000001,
        });
        bridge.handle_command(SocialCommand::InviteFriend {
            request_id: 4,
            friend_id: 76561198000000001,
            appid: 730,
            lobby_id: Some(109775241000123456),
            connect: None,
        });
        bridge.handle_command(SocialCommand::LoadHistory {
            friend_id: 76561198000000001,
        });
        bridge.handle_command(SocialCommand::ClearUnread {
            friend_id: 76561198000000001,
            ack_timestamp: Some(1700000100),
        });
        assert!(bridge.has_pending_unified());
        assert!(bridge.pump_callbacks());
        assert!(!bridge.has_pending_unified());
        bridge.handle_command(SocialCommand::SetActiveChat {
            friend_id: Some(76561198000000001),
        });
        assert!(avatar_dir.join("muted_friend_restore.json").is_file());
        bridge.restore_muted_friend_sync();
        assert!(!avatar_dir.join("muted_friend_restore.json").exists());
        assert!(avatar_dir.join("76561198000000000.png").is_file());
        assert!(avatar_dir.join("76561198000000001.png").is_file());
    }
}
