use crate::{client_control, steam_control};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonaState {
    Offline,
    Online,
    Busy,
    Away,
    Snooze,
    LookingToTrade,
    LookingToPlay,
    Invisible,
}

impl PersonaState {
    pub fn from_steam_enum(code: i32) -> Self {
        match code {
            1 => Self::Online,
            2 => Self::Busy,
            3 => Self::Away,
            4 => Self::Snooze,
            5 => Self::LookingToTrade,
            6 => Self::LookingToPlay,
            7 => Self::Invisible,
            _ => Self::Offline,
        }
    }

    pub fn to_steam_enum(self) -> i32 {
        match self {
            Self::Offline => 0,
            Self::Online => 1,
            Self::Busy => 2,
            Self::Away => 3,
            Self::Snooze => 4,
            Self::LookingToTrade => 5,
            Self::LookingToPlay => 6,
            Self::Invisible => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::Online => "Online",
            Self::Busy => "Busy",
            Self::Away => "Away",
            Self::Snooze => "Snooze",
            Self::LookingToTrade => "Looking to Trade",
            Self::LookingToPlay => "Looking to Play",
            Self::Invisible => "Invisible",
        }
    }

    pub fn is_online(self) -> bool {
        !matches!(self, Self::Offline | Self::Invisible)
    }

    pub fn steam_status_slug(self) -> Option<&'static str> {
        match self {
            Self::Online => Some("online"),
            Self::Away => Some("away"),
            Self::Invisible => Some("invisible"),
            Self::Offline => Some("offline"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendGame {
    pub appid: u32,
    pub game_name: Option<String>,
    pub lobby_id: Option<u64>,
    pub server_ip: Option<String>,
    pub connect_string: Option<String>,
    pub rich_presence_status: Option<String>,
    pub party_size: Option<u32>,
    pub extra_info: Option<String>,
}

impl FriendGame {
    pub fn is_joinable(&self) -> bool {
        self.appid != 0
            && (self.lobby_id.is_some()
                || self.connect_string.is_some()
                || self.server_ip.is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendInfo {
    pub steam_id: u64,
    pub name: String,
    pub nickname: Option<String>,
    pub state: PersonaState,
    pub in_game: Option<FriendGame>,
    pub avatar_path: Option<PathBuf>,
    #[serde(default)]
    pub unread_count: u32,
    #[serde(default)]
    pub has_offline_messages: bool,
}

impl FriendInfo {
    pub fn display_name(&self) -> &str {
        self.nickname
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.name)
    }

    pub fn sort_rank(&self) -> (u8, bool, String) {
        let bucket = if self.in_game.is_some() {
            0
        } else if self.state.is_online() {
            1
        } else {
            2
        };
        let has_unread = self.unread_count > 0 || self.has_offline_messages;
        (bucket, !has_unread, self.display_name().to_lowercase())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfProfile {
    pub steam_id: u64,
    pub name: String,
    pub state: PersonaState,
    pub avatar_path: Option<PathBuf>,
    pub in_game: Option<FriendGame>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInvite {
    pub id: String,
    pub friend_id: u64,
    pub friend_name: String,
    pub appid: u32,
    pub game_name: Option<String>,
    pub lobby_id: Option<u64>,
    pub connect_string: Option<String>,
    pub server_addr: Option<String>,
    pub received_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: u64,
    pub friend_id: u64,
    pub sender_id: u64,
    pub outgoing: bool,
    pub text: String,
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<GameInvite>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialCapabilities {
    pub can_set_status: bool,
    pub can_hot_join: bool,
    pub can_invite: bool,
    pub can_send_chat: bool,
    pub can_read_rich_presence: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SocialSnapshot {
    pub version: u64,
    pub connected: bool,
    pub steam_available: bool,
    pub steam_root: Option<String>,
    pub capabilities: SocialCapabilities,
    pub me: Option<SelfProfile>,
    pub friends: Vec<FriendInfo>,
    pub invites: Vec<GameInvite>,
    pub chats: HashMap<u64, Vec<ChatMessage>>,
    pub error: Option<String>,
}

impl SocialSnapshot {
    pub fn online_count(&self) -> usize {
        self.friends
            .iter()
            .filter(|f| f.in_game.is_some() || f.state.is_online())
            .count()
    }

    pub fn unread_total(&self) -> u32 {
        self.friends.iter().map(|f| f.unread_count).sum()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SocialNotification {
    FriendMessage {
        friend_id: u64,
        friend_name: String,
        text: String,
    },
    GameInvite {
        invite: GameInvite,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum SocialCommand {
    Refresh,
    SetPersonaState {
        request_id: u64,
        state: PersonaState,
    },
    SendMessage {
        request_id: u64,
        friend_id: u64,
        text: String,
    },
    LoadHistory {
        friend_id: u64,
    },
    ClearUnread {
        friend_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ack_timestamp: Option<u64>,
    },
    SetActiveChat {
        friend_id: Option<u64>,
    },
    NotifyLobbyJoin {
        request_id: u64,
        appid: u32,
        lobby_id: u64,
        friend_id: u64,
    },
    NotifyRichPresenceJoin {
        request_id: u64,
        appid: u32,
        friend_id: u64,
        connect: String,
    },
    NotifyGameServerChange {
        request_id: u64,
        server: String,
        password: String,
    },
    InviteFriend {
        request_id: u64,
        friend_id: u64,
        appid: u32,
        lobby_id: Option<u64>,
        connect: Option<String>,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveChatSession {
    pub friend_id: u64,
    pub last_message: u64,
    pub last_view: u64,
    pub unread_count: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SocialEvent {
    Ready {
        me: SelfProfile,
        friends: Vec<FriendInfo>,
        capabilities: SocialCapabilities,
    },
    SelfUpdated {
        me: SelfProfile,
    },
    FriendUpdated {
        friend: FriendInfo,
    },
    MessageReceived {
        message: ChatMessage,
    },
    ChatHistory {
        friend_id: u64,
        messages: Vec<ChatMessage>,
    },
    ActiveSessions {
        sessions: Vec<ActiveChatSession>,
    },
    InviteReceived {
        invite: GameInvite,
    },
    ActionResult {
        request_id: u64,
        ok: bool,
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timestamp: Option<u64>,
    },
    Disconnected {
        reason: String,
    },
}

pub fn parse_invite_from_text(
    text: &str,
    friend_id: u64,
    friend_name: &str,
    friend_game: Option<&FriendGame>,
    is_invite_entry: bool,
    timestamp: u64,
) -> Option<GameInvite> {
    if let Some(pos) = text.find("steam://joinlobby/") {
        let rest = &text[pos + "steam://joinlobby/".len()..];
        let token = rest.split_whitespace().next().unwrap_or(rest);
        let parts: Vec<&str> = token.split('/').collect();
        if parts.len() >= 2
            && let (Ok(appid), Ok(lobby_id)) = (parts[0].parse::<u32>(), parts[1].parse::<u64>())
        {
            return Some(GameInvite {
                id: format!("lobby:{friend_id}:{lobby_id}:{timestamp}"),
                friend_id,
                friend_name: friend_name.to_owned(),
                appid,
                game_name: friend_game.and_then(|g| g.game_name.clone()),
                lobby_id: Some(lobby_id),
                connect_string: None,
                server_addr: None,
                received_at: timestamp,
            });
        }
    }

    if text.contains("[lobbyinvite") {
        let appid = extract_bb_attr(text, "appid").and_then(|s| s.parse::<u32>().ok());
        let lobby_id = extract_bb_attr(text, "lobby")
            .or_else(|| extract_bb_attr(text, "lobbyid"))
            .and_then(|s| s.parse::<u64>().ok());
        if let (Some(appid), Some(lobby_id)) = (appid, lobby_id) {
            return Some(GameInvite {
                id: format!("lobby:{friend_id}:{lobby_id}:{timestamp}"),
                friend_id,
                friend_name: friend_name.to_owned(),
                appid,
                game_name: friend_game.and_then(|g| g.game_name.clone()),
                lobby_id: Some(lobby_id),
                connect_string: None,
                server_addr: None,
                received_at: timestamp,
            });
        }
    }

    if text.contains("[gameinvite") {
        let appid = extract_bb_attr(text, "appid").and_then(|s| s.parse::<u32>().ok());
        let connect = extract_bb_attr(text, "connect")
            .or_else(|| friend_game.and_then(|g| g.connect_string.clone()));
        if let Some(appid) = appid {
            return Some(GameInvite {
                id: format!("game:{friend_id}:{appid}:{timestamp}"),
                friend_id,
                friend_name: friend_name.to_owned(),
                appid,
                game_name: friend_game.and_then(|g| g.game_name.clone()),
                lobby_id: friend_game.and_then(|g| g.lobby_id),
                connect_string: connect,
                server_addr: friend_game.and_then(|g| g.server_ip.clone()),
                received_at: timestamp,
            });
        }
    }

    if is_invite_entry {
        let appid = friend_game.map(|g| g.appid).unwrap_or(0);
        let connect = if !text.trim().is_empty() && !text.contains("[lobbyinvite") {
            Some(text.trim().to_owned())
        } else {
            friend_game.and_then(|g| g.connect_string.clone())
        };
        if appid != 0 || connect.is_some() {
            return Some(GameInvite {
                id: format!("invite:{friend_id}:{appid}:{timestamp}"),
                friend_id,
                friend_name: friend_name.to_owned(),
                appid,
                game_name: friend_game.and_then(|g| g.game_name.clone()),
                lobby_id: friend_game.and_then(|g| g.lobby_id),
                connect_string: connect,
                server_addr: friend_game.and_then(|g| g.server_ip.clone()),
                received_at: timestamp,
            });
        }
    }

    None
}

fn extract_bb_attr(text: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=");
    let pos = text.find(&needle)?;
    let rest = &text[pos + needle.len()..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        Some(quoted[..end].to_owned())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ']')
            .unwrap_or(rest.len());
        Some(rest[..end].to_owned())
    }
}

pub fn clean_steam_bbcode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'[' | b']' | b'\\') {
            out.push(bytes[i + 1] as char);
            i += 2;
            continue;
        }
        if bytes[i] == b'['
            && let Some(close_rel) = raw[i..].find(']')
        {
            let tag_inner = &raw[i + 1..i + close_rel];
            let trimmed = tag_inner.trim();
            let lower = trimmed.to_ascii_lowercase();
            let tag_name = lower
                .strip_prefix('/')
                .unwrap_or(&lower)
                .split(|c: char| c.is_whitespace() || c == '=')
                .next()
                .unwrap_or("");
            let is_known = matches!(
                tag_name,
                "url"
                    | "spoiler"
                    | "code"
                    | "pre"
                    | "quote"
                    | "b"
                    | "i"
                    | "u"
                    | "strike"
                    | "img"
                    | "emoticon"
                    | "sticker"
                    | "lobbyinvite"
                    | "gameinvite"
                    | "mention"
                    | "og"
                    | "random"
                    | "flip"
                    | "me"
            );
            if is_known {
                if !lower.starts_with('/') {
                    if tag_name == "sticker"
                        && let Some(kind) = extract_bb_attr(trimmed, "type")
                    {
                        out.push_str(&format!("[Sticker: {kind}]"));
                    } else if tag_name == "img"
                        && let Some(src) = extract_bb_attr(trimmed, "src")
                    {
                        out.push_str(&src);
                    }
                }
                i += close_rel + 1;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.trim().to_owned()
}

pub fn format_local_hhmm(timestamp: u64) -> String {
    if timestamp == 0 {
        return String::new();
    }
    use chrono::{Local, TimeZone};
    let Some(dt) = Local.timestamp_opt(timestamp as i64, 0).single() else {
        return String::new();
    };
    let today = Local::now().date_naive();
    let msg_date = dt.date_naive();
    if msg_date == today {
        dt.format("%H:%M").to_string()
    } else if today.signed_duration_since(msg_date).num_days() == 1 {
        dt.format("Yesterday, %H:%M").to_string()
    } else {
        dt.format("%b %-d, %H:%M").to_string()
    }
}

pub fn build_join_launch_args(
    lobby_id: Option<u64>,
    connect_string: Option<&str>,
    server_addr: Option<&str>,
) -> Vec<String> {
    if let Some(lobby) = lobby_id {
        return vec!["+connect_lobby".into(), lobby.to_string()];
    }
    if let Some(connect) = connect_string {
        let trimmed = connect.trim();
        if !trimmed.is_empty() {
            if let Some(parts) = shlex::split(trimmed) {
                if !parts.is_empty() {
                    return parts;
                }
            }
            return trimmed.split_whitespace().map(str::to_owned).collect();
        }
    }
    if let Some(addr) = server_addr {
        let trimmed = addr.trim();
        if !trimmed.is_empty() {
            return vec!["+connect".into(), trimmed.to_owned()];
        }
    }
    Vec::new()
}

fn is_duplicate_chat_msg(existing: &ChatMessage, msg: &ChatMessage) -> bool {
    existing.outgoing == msg.outgoing
        && existing.timestamp.abs_diff(msg.timestamp) <= 30
        && (existing.text == msg.text
            || match (&existing.invite, &msg.invite) {
                (Some(a), Some(b)) => a.appid == b.appid && a.lobby_id == b.lobby_id,
                _ => false,
            })
}

fn dedupe_chat_messages(messages: &mut Vec<ChatMessage>) {
    messages.sort_by_key(|m| (m.timestamp, m.id));
    let mut cleaned: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    for msg in messages.drain(..) {
        if !cleaned.iter().any(|e| is_duplicate_chat_msg(e, &msg)) {
            cleaned.push(msg);
        }
    }
    *messages = cleaned;
}

struct SharedState {
    snapshot: SocialSnapshot,
    app_names: HashMap<u32, String>,
    notifications: Vec<SocialNotification>,
    pending_results: HashMap<u64, std::sync::mpsc::Sender<Result<Option<u64>, String>>>,
    stdin: Option<ChildStdin>,
    child_pid: Option<u32>,
    history_path: PathBuf,
    next_local_msg_id: u64,
    started_at: u64,
    active_chat: Option<u64>,
}

impl SharedState {
    fn bump(&mut self) {
        self.snapshot.version = self.snapshot.version.wrapping_add(1);
    }

    fn resolve_game_name(&self, appid: u32) -> Option<String> {
        self.app_names.get(&appid).cloned()
    }

    fn hydrate_friend(&self, friend: &mut FriendInfo) {
        if let Some(game) = &mut friend.in_game
            && game.game_name.is_none()
        {
            game.game_name = self.resolve_game_name(game.appid);
        }
    }

    fn hydrate_self(&self, me: &mut SelfProfile) {
        if let Some(game) = &mut me.in_game
            && game.game_name.is_none()
        {
            game.game_name = self.resolve_game_name(game.appid);
        }
    }

    fn hydrate_invite(&self, invite: &mut GameInvite) {
        if invite.game_name.is_none() {
            invite.game_name = self.resolve_game_name(invite.appid);
        }
    }

    fn sort_friends(&mut self) {
        self.snapshot.friends.sort_by_key(FriendInfo::sort_rank);
    }

    fn save_chats(&self) {
        let trimmed: HashMap<u64, Vec<ChatMessage>> = self
            .snapshot
            .chats
            .iter()
            .map(|(&fid, msgs)| {
                let start = msgs.len().saturating_sub(120);
                (fid, msgs[start..].to_vec())
            })
            .collect();
        let _ = crate::storage::write_json(&self.history_path, &trimmed);
    }

    fn send_cmd(&mut self, cmd: &SocialCommand) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("Steam social helper is not connected".into());
        };
        let line = serde_json::to_string(cmd).map_err(|e| e.to_string())?;
        writeln!(stdin, "{line}").map_err(|e| format!("Could not reach Steam helper: {e}"))?;
        stdin
            .flush()
            .map_err(|e| format!("Could not flush Steam helper command: {e}"))
    }
}

pub struct SocialManager {
    state: Arc<Mutex<SharedState>>,
    avatar_dir: PathBuf,
    shutdown: Arc<AtomicBool>,
    started: AtomicBool,
    next_request_id: AtomicU64,
}

impl SocialManager {
    pub fn new(data_dir: &Path, cache_dir: &Path) -> Self {
        let history_path = data_dir.join("steam_chat_history.json");
        let avatar_dir = cache_dir.join("avatars").join("steam");
        let mut snapshot = std::env::var_os("RAESIR_SOCIAL_FIXTURE")
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<SocialSnapshot>(&bytes).ok())
            .unwrap_or_default();
        if snapshot.chats.is_empty() {
            snapshot.chats = std::fs::read(&history_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
        }
        for msgs in snapshot.chats.values_mut() {
            dedupe_chat_messages(msgs);
        }
        Self {
            state: Arc::new(Mutex::new(SharedState {
                snapshot,
                app_names: HashMap::new(),
                notifications: Vec::new(),
                pending_results: HashMap::new(),
                stdin: None,
                child_pid: None,
                history_path,
                next_local_msg_id: 1_000_000,
                started_at: crate::util::unix_now(),
                active_chat: None,
            })),
            avatar_dir,
            shutdown: Arc::new(AtomicBool::new(false)),
            started: AtomicBool::new(false),
            next_request_id: AtomicU64::new(1),
        }
    }

    pub fn start(&self) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        if std::env::var_os("RAESIR_SOCIAL_FIXTURE").is_some()
            || std::env::var_os("RAESIR_DISABLE_STEAM_IPC").is_some()
            || !crate::steam_ipc::supported()
        {
            return;
        }
        let state = self.state.clone();
        let avatar_dir = self.avatar_dir.clone();
        let shutdown = self.shutdown.clone();
        thread::spawn(move || supervisor_loop(state, avatar_dir, shutdown));
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.send_cmd(&SocialCommand::Shutdown);
        guard.stdin = None;
    }

    pub fn update_app_names(&self, names: HashMap<u32, String>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.app_names.extend(names);
        let app_names = guard.app_names.clone();
        if let Some(me) = &mut guard.snapshot.me
            && let Some(game) = &mut me.in_game
            && let Some(name) = app_names.get(&game.appid)
        {
            game.game_name = Some(name.clone());
        }
        for friend in &mut guard.snapshot.friends {
            if let Some(game) = &mut friend.in_game
                && let Some(name) = app_names.get(&game.appid)
            {
                game.game_name = Some(name.clone());
            }
        }
        for invite in &mut guard.snapshot.invites {
            if let Some(name) = app_names.get(&invite.appid) {
                invite.game_name = Some(name.clone());
            }
        }
        for messages in guard.snapshot.chats.values_mut() {
            for msg in messages {
                if let Some(invite) = &mut msg.invite
                    && let Some(name) = app_names.get(&invite.appid)
                {
                    invite.game_name = Some(name.clone());
                }
            }
        }
        guard.bump();
    }

    pub fn snapshot(&self) -> SocialSnapshot {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot
            .clone()
    }

    pub fn drain_notifications(&self) -> Vec<SocialNotification> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut guard.notifications)
    }

    pub fn refresh(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.send_cmd(&SocialCommand::Refresh);
    }

    pub fn mark_chat_read(&self, friend_id: u64) {
        self.clear_unread_inner(friend_id, true);
    }

    pub fn ack_chat_read(&self, friend_id: u64) {
        self.clear_unread_inner(friend_id, false);
    }

    pub fn set_active_chat(&self, friend_id: Option<u64>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.active_chat == friend_id {
            return;
        }
        guard.active_chat = friend_id;
        let _ = guard.send_cmd(&SocialCommand::SetActiveChat { friend_id });
    }

    fn clear_unread_inner(&self, friend_id: u64, load_history: bool) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        let mut had_unread = false;
        if let Some(friend) = guard
            .snapshot
            .friends
            .iter_mut()
            .find(|f| f.steam_id == friend_id)
        {
            if friend.unread_count > 0 || friend.has_offline_messages {
                had_unread = true;
                friend.unread_count = 0;
                friend.has_offline_messages = false;
                changed = true;
            }
        }
        let ack_timestamp = had_unread.then(|| {
            guard
                .snapshot
                .chats
                .get(&friend_id)
                .and_then(|msgs| msgs.iter().map(|m| m.timestamp).max())
                .filter(|&ts| ts > 0)
                .unwrap_or_else(crate::util::unix_now)
        });
        let _ = guard.send_cmd(&SocialCommand::ClearUnread {
            friend_id,
            ack_timestamp,
        });
        if load_history {
            let _ = guard.send_cmd(&SocialCommand::LoadHistory { friend_id });
        }
        if changed {
            guard.sort_friends();
            guard.bump();
        }
    }

    pub fn dismiss_invite(&self, invite_id: &str) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let before = guard.snapshot.invites.len();
        guard.snapshot.invites.retain(|i| i.id != invite_id);
        if guard.snapshot.invites.len() != before {
            guard.bump();
        }
    }

    pub fn start_steam_background(&self) -> Result<(), String> {
        let clients = client_control::clients();
        let client = clients
            .first()
            .ok_or_else(|| "No local Steam installation was found".to_owned())?;
        client_control::start_background(Path::new(&client.root))
    }

    pub fn set_persona_state(&self, state: PersonaState) -> Result<(), String> {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        self.call_helper(
            request_id,
            SocialCommand::SetPersonaState { request_id, state },
        )
    }

    pub fn send_message(&self, friend_id: u64, text: &str) -> Result<(), String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        let server_ts = self.call_helper_ts(
            request_id,
            SocialCommand::SendMessage {
                request_id,
                friend_id,
                text: trimmed.to_owned(),
            },
        )?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let me_id = guard.snapshot.me.as_ref().map(|m| m.steam_id).unwrap_or(0);
        let id = guard.next_local_msg_id;
        guard.next_local_msg_id += 1;
        let msg = ChatMessage {
            id,
            friend_id,
            sender_id: me_id,
            outgoing: true,
            text: trimmed.to_owned(),
            timestamp: server_ts.unwrap_or_else(crate::util::unix_now),
            invite: None,
        };
        let entry = guard.snapshot.chats.entry(friend_id).or_default();
        if !entry.iter().any(|e| is_duplicate_chat_msg(e, &msg)) {
            entry.push(msg);
        }
        guard.save_chats();
        guard.bump();
        Ok(())
    }

    pub fn join_friend(&self, friend_id: u64, running_appids: &[u32]) -> Result<(), String> {
        let (game, root) = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let friend = guard
                .snapshot
                .friends
                .iter()
                .find(|f| f.steam_id == friend_id)
                .ok_or_else(|| "Friend not found".to_owned())?;
            let game = friend
                .in_game
                .clone()
                .ok_or_else(|| "Friend is not currently in a game".to_owned())?;
            (game, guard.snapshot.steam_root.clone())
        };
        self.join_target(
            friend_id,
            game.appid,
            game.lobby_id,
            game.connect_string.as_deref(),
            game.server_ip.as_deref(),
            running_appids,
            root.as_deref(),
        )
    }

    pub fn accept_invite(&self, invite_id: &str, running_appids: &[u32]) -> Result<(), String> {
        let (invite, root) = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let invite = guard
                .snapshot
                .invites
                .iter()
                .find(|i| i.id == invite_id)
                .cloned()
                .ok_or_else(|| "Invite is no longer active".to_owned())?;
            (invite, guard.snapshot.steam_root.clone())
        };
        let res = self.join_target(
            invite.friend_id,
            invite.appid,
            invite.lobby_id,
            invite.connect_string.as_deref(),
            invite.server_addr.as_deref(),
            running_appids,
            root.as_deref(),
        );
        if res.is_ok() {
            self.dismiss_invite(invite_id);
        }
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn join_target(
        &self,
        friend_id: u64,
        appid: u32,
        lobby_id: Option<u64>,
        connect_string: Option<&str>,
        server_addr: Option<&str>,
        running_appids: &[u32],
        steam_root: Option<&str>,
    ) -> Result<(), String> {
        if appid == 0 {
            return Err("No Steam game ID associated with this session".into());
        }
        let is_running = running_appids.contains(&appid);
        if is_running {
            let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
            if let Some(lobby) = lobby_id {
                return self.call_helper(
                    request_id,
                    SocialCommand::NotifyLobbyJoin {
                        request_id,
                        appid,
                        lobby_id: lobby,
                        friend_id,
                    },
                );
            }
            if let Some(connect) = connect_string {
                return self.call_helper(
                    request_id,
                    SocialCommand::NotifyRichPresenceJoin {
                        request_id,
                        appid,
                        friend_id,
                        connect: connect.to_owned(),
                    },
                );
            }
            if let Some(server) = server_addr {
                return self.call_helper(
                    request_id,
                    SocialCommand::NotifyGameServerChange {
                        request_id,
                        server: server.to_owned(),
                        password: String::new(),
                    },
                );
            }
            return Err("No lobby or connect string available to join".into());
        }

        let root_path = steam_root
            .map(PathBuf::from)
            .or_else(|| client_control::clients().first().map(|c| PathBuf::from(&c.root)))
            .ok_or_else(|| "Steam client installation not found".to_owned())?;
        let install_dir = steam_control::installed_app_dir(&root_path, appid)
            .ok_or_else(|| "This Steam game is not installed locally".to_owned())?;
        let args = build_join_launch_args(lobby_id, connect_string, server_addr);
        client_control::launch_app(&root_path, appid, &install_dir, &args)
    }

    pub fn invite_friend(&self, friend_id: u64) -> Result<(), String> {
        let my_game = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .snapshot
                .me
                .as_ref()
                .and_then(|me| me.in_game.clone())
                .ok_or_else(|| "Start a Steam multiplayer game first to invite friends".to_owned())?
        };
        if !my_game.is_joinable() {
            return Err("Your current game has no joinable Steam lobby or connect string yet".into());
        }
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        self.call_helper(
            request_id,
            SocialCommand::InviteFriend {
                request_id,
                friend_id,
                appid: my_game.appid,
                lobby_id: my_game.lobby_id,
                connect: my_game.connect_string,
            },
        )
    }

    fn call_helper(&self, request_id: u64, cmd: SocialCommand) -> Result<(), String> {
        self.call_helper_ts(request_id, cmd).map(|_| ())
    }

    fn call_helper_ts(&self, request_id: u64, cmd: SocialCommand) -> Result<Option<u64>, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.pending_results.insert(request_id, tx);
            if let Err(err) = guard.send_cmd(&cmd) {
                guard.pending_results.remove(&request_id);
                return Err(err);
            }
        }
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.pending_results.remove(&request_id);
                Err("Steam social helper timed out".into())
            }
        }
    }
}

fn supervisor_loop(
    state: Arc<Mutex<SharedState>>,
    avatar_dir: PathBuf,
    shutdown: Arc<AtomicBool>,
) {
    let mut auto_started = false;
    while !shutdown.load(Ordering::SeqCst) {
        let clients = client_control::clients();
        let steam_available = !clients.is_empty();
        {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.snapshot.steam_available != steam_available {
                guard.snapshot.steam_available = steam_available;
                guard.bump();
            }
        }
        let Some(client) = clients.first() else {
            sleep_interruptible(&shutdown, Duration::from_secs(8));
            continue;
        };
        let root = PathBuf::from(&client.root);
        if let Ok(games) = crate::steam_ipc::catalog_for_root(&root) {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            for g in games {
                guard.app_names.entry(g.appid).or_insert(g.name);
            }
            guard.snapshot.steam_root = Some(client.root.clone());
        } else {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.snapshot.steam_root = Some(client.root.clone());
        }

        let Some(mut child) = spawn_helper(&root, &avatar_dir) else {
            sleep_interruptible(&shutdown, Duration::from_secs(5));
            continue;
        };

        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            sleep_interruptible(&shutdown, Duration::from_secs(5));
            continue;
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            sleep_interruptible(&shutdown, Duration::from_secs(5));
            continue;
        };

        {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.stdin = Some(stdin);
            guard.child_pid = Some(child.id());
        }

        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            let Ok(line) = line else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(event) = serde_json::from_str::<SocialEvent>(trimmed) {
                let steam_not_running = matches!(
                    &event,
                    SocialEvent::Disconnected { reason } if reason == "Steam is not running"
                );
                apply_event(&state, event);
                if steam_not_running
                    && !auto_started
                    && std::env::var_os("RAESIR_DISABLE_STEAM_IPC").is_none()
                    && std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none()
                {
                    auto_started = true;
                    if client_control::start_background(&root).is_ok() {
                        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        if !guard.snapshot.connected {
                            guard.snapshot.error = Some("Starting Steam in background…".into());
                            guard.bump();
                        }
                    }
                }
            }
        }

        {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.stdin = None;
            guard.child_pid = None;
            for (_, tx) in guard.pending_results.drain() {
                let _ = tx.send(Err("Steam social helper disconnected".into()));
            }
            if guard.snapshot.connected {
                guard.snapshot.connected = false;
                guard.bump();
            }
        }
        let _ = child.kill();
        let _ = child.wait();

        sleep_interruptible(&shutdown, Duration::from_secs(4));
    }
}

fn spawn_helper(root: &Path, avatar_dir: &Path) -> Option<Child> {
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.arg("--steam-social")
        .arg(root)
        .arg(avatar_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn().ok()
}

fn apply_event(state: &Arc<Mutex<SharedState>>, event: SocialEvent) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    match event {
        SocialEvent::Ready {
            mut me,
            mut friends,
            capabilities,
        } => {
            guard.hydrate_self(&mut me);
            let prev_unread: HashMap<u64, u32> = guard
                .snapshot
                .friends
                .iter()
                .map(|f| (f.steam_id, f.unread_count))
                .collect();
            for friend in &mut friends {
                guard.hydrate_friend(friend);
                if let Some(&unread) = prev_unread.get(&friend.steam_id) {
                    friend.unread_count = unread;
                }
            }
            guard.snapshot.connected = true;
            guard.snapshot.error = None;
            guard.snapshot.capabilities = capabilities;
            guard.snapshot.me = Some(me);
            guard.snapshot.friends = friends;
            guard.sort_friends();
            if let Some(fid) = guard.active_chat {
                let _ = guard.send_cmd(&SocialCommand::SetActiveChat {
                    friend_id: Some(fid),
                });
            }
            guard.bump();
        }
        SocialEvent::SelfUpdated { mut me } => {
            guard.hydrate_self(&mut me);
            guard.snapshot.me = Some(me);
            guard.bump();
        }
        SocialEvent::FriendUpdated { mut friend } => {
            guard.hydrate_friend(&mut friend);
            if let Some(existing) = guard
                .snapshot
                .friends
                .iter_mut()
                .find(|f| f.steam_id == friend.steam_id)
            {
                friend.unread_count = existing.unread_count;
                *existing = friend;
            } else {
                guard.snapshot.friends.push(friend);
            }
            guard.sort_friends();
            guard.bump();
        }
        SocialEvent::MessageReceived { mut message } => {
            if let Some(invite) = &mut message.invite {
                guard.hydrate_invite(invite);
            }
            let friend_id = message.friend_id;
            let duplicate = guard
                .snapshot
                .chats
                .get(&friend_id)
                .is_some_and(|entry| entry.iter().any(|e| is_duplicate_chat_msg(e, &message)));
            if duplicate {
                return;
            }
            let friend_name = guard
                .snapshot
                .friends
                .iter()
                .find(|f| f.steam_id == friend_id)
                .map(|f| f.display_name().to_owned())
                .unwrap_or_else(|| "Steam Friend".to_owned());
            if !message.outgoing {
                if let Some(friend) = guard
                    .snapshot
                    .friends
                    .iter_mut()
                    .find(|f| f.steam_id == friend_id)
                {
                    friend.unread_count = friend.unread_count.saturating_add(1);
                }
                if message.invite.is_none() {
                    guard.notifications.push(SocialNotification::FriendMessage {
                        friend_id,
                        friend_name,
                        text: message.text.clone(),
                    });
                }
            }
            guard
                .snapshot
                .chats
                .entry(friend_id)
                .or_default()
                .push(message);
            guard.save_chats();
            guard.bump();
        }
        SocialEvent::ChatHistory {
            friend_id,
            messages,
        } => {
            let friend_name = guard
                .snapshot
                .friends
                .iter()
                .find(|f| f.steam_id == friend_id)
                .map(|f| f.display_name().to_owned())
                .unwrap_or_else(|| "Steam Friend".to_owned());
            let started_at = guard.started_at;
            let mut new_incoming: Vec<(String, Option<GameInvite>)> = Vec::new();
            let mut added_any = false;
            {
                let SharedState {
                    snapshot,
                    app_names,
                    ..
                } = &mut *guard;
                let entry = snapshot.chats.entry(friend_id).or_default();
                for mut msg in messages {
                    if let Some(invite) = &mut msg.invite
                        && invite.game_name.is_none()
                    {
                        invite.game_name = app_names.get(&invite.appid).cloned();
                    }
                    if !entry.iter().any(|e| is_duplicate_chat_msg(e, &msg)) {
                        if !msg.outgoing && msg.timestamp.saturating_add(15) >= started_at {
                            new_incoming.push((msg.text.clone(), msg.invite.clone()));
                        }
                        entry.push(msg);
                        added_any = true;
                    }
                }
                if added_any {
                    entry.sort_by_key(|m| (m.timestamp, m.id));
                }
            }
            if !new_incoming.is_empty() {
                if let Some(friend) = guard
                    .snapshot
                    .friends
                    .iter_mut()
                    .find(|f| f.steam_id == friend_id)
                {
                    friend.unread_count = friend
                        .unread_count
                        .saturating_add(new_incoming.len() as u32);
                }
                for (text, invite) in new_incoming {
                    if let Some(inv) = invite {
                        let exists = guard.snapshot.invites.iter().any(|existing| {
                            existing.friend_id == inv.friend_id
                                && existing.appid == inv.appid
                                && existing.lobby_id == inv.lobby_id
                                && existing.connect_string == inv.connect_string
                        });
                        if !exists {
                            guard.snapshot.invites.insert(0, inv.clone());
                            guard.snapshot.invites.truncate(16);
                            guard
                                .notifications
                                .push(SocialNotification::GameInvite { invite: inv });
                        }
                    } else {
                        guard.notifications.push(SocialNotification::FriendMessage {
                            friend_id,
                            friend_name: friend_name.clone(),
                            text,
                        });
                    }
                }
                guard.sort_friends();
            }
            if added_any {
                guard.save_chats();
                guard.bump();
            }
        }
        SocialEvent::ActiveSessions { sessions } => {
            let mut changed = false;
            for session in sessions {
                if let Some(friend) = guard
                    .snapshot
                    .friends
                    .iter_mut()
                    .find(|f| f.steam_id == session.friend_id)
                {
                    if session.unread_count > friend.unread_count {
                        friend.unread_count = session.unread_count;
                        changed = true;
                    }
                    if session.unread_count > 0 && !friend.has_offline_messages {
                        friend.has_offline_messages = true;
                        changed = true;
                    }
                }
            }
            if changed {
                guard.sort_friends();
                guard.bump();
            }
        }
        SocialEvent::InviteReceived { mut invite } => {
            guard.hydrate_invite(&mut invite);
            let exists = guard.snapshot.invites.iter().any(|existing| {
                existing.friend_id == invite.friend_id
                    && existing.appid == invite.appid
                    && existing.lobby_id == invite.lobby_id
                    && existing.connect_string == invite.connect_string
            });
            if !exists {
                guard.snapshot.invites.insert(0, invite.clone());
                guard.snapshot.invites.truncate(16);
                guard
                    .notifications
                    .push(SocialNotification::GameInvite { invite });
                guard.bump();
            }
        }
        SocialEvent::ActionResult {
            request_id,
            ok,
            error,
            timestamp,
        } => {
            if let Some(tx) = guard.pending_results.remove(&request_id) {
                let res = if ok {
                    Ok(timestamp)
                } else {
                    Err(error.unwrap_or_else(|| "Steam action failed".into()))
                };
                let _ = tx.send(res);
            }
        }
        SocialEvent::Disconnected { reason } => {
            guard.snapshot.connected = false;
            guard.snapshot.error = Some(reason);
            guard.bump();
        }
    }
}

fn sleep_interruptible(shutdown: &AtomicBool, total: Duration) {
    let mut waited = Duration::ZERO;
    while waited < total && !shutdown.load(Ordering::SeqCst) {
        let step = Duration::from_millis(200).min(total - waited);
        thread::sleep(step);
        waited += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_lobby_and_bbcode_invites() {
        let invite = parse_invite_from_text(
            "steam://joinlobby/730/109775241000123456/76561198000000001",
            76561198000000001,
            "Alex",
            None,
            false,
            1700000000,
        )
        .unwrap();
        assert_eq!(invite.appid, 730);
        assert_eq!(invite.lobby_id, Some(109775241000123456));
        assert_eq!(invite.friend_name, "Alex");

        let bb = parse_invite_from_text(
            r#"[lobbyinvite  appid="3241660" lobbyid="109775243416769167"][/lobbyinvite]"#,
            76561198000000002,
            "Estriper",
            None,
            false,
            1700000001,
        )
        .unwrap();
        assert_eq!(bb.appid, 3241660);
        assert_eq!(bb.lobby_id, Some(109775243416769167));

        let rp = parse_invite_from_text(
            r#"[gameinvite appid="1422450" connect="+connect 10.0.0.5:27015"][/gameinvite]"#,
            76561198000000003,
            "Kai",
            None,
            true,
            1700000002,
        )
        .unwrap();
        assert_eq!(rp.appid, 1422450);
        assert_eq!(rp.connect_string.as_deref(), Some("+connect 10.0.0.5:27015"));
    }

    #[test]
    fn cleans_steam_bbcode_for_chat_display() {
        assert_eq!(
            clean_steam_bbcode(r#"[url=https://example.com]example[/url]"#),
            "example"
        );
        assert_eq!(
            clean_steam_bbcode(r#"hello \[world\] \\ test"#),
            "hello [world] \\ test"
        );
        assert_eq!(
            clean_steam_bbcode(r#"[sticker type="wave"][/sticker]"#),
            "[Sticker: wave]"
        );
        assert_eq!(
            clean_steam_bbcode(
                r#"[lobbyinvite  appid="3241660" lobbyid="109775243416769167"][/lobbyinvite]"#
            ),
            ""
        );
    }

    #[test]
    fn builds_launch_args_for_lobby_connect_and_server() {
        assert_eq!(
            build_join_launch_args(Some(12345), None, None),
            vec!["+connect_lobby", "12345"]
        );
        assert_eq!(
            build_join_launch_args(None, Some("+connect \"127.0.0.1:27015\" +pass secret"), None),
            vec!["+connect", "127.0.0.1:27015", "+pass", "secret"]
        );
        assert_eq!(
            build_join_launch_args(None, None, Some("192.168.1.5:27015")),
            vec!["+connect", "192.168.1.5:27015"]
        );
    }

    #[test]
    fn sorts_in_game_then_online_then_offline() {
        let mk = |id, name: &str, state, in_game| FriendInfo {
            steam_id: id,
            name: name.into(),
            nickname: None,
            state,
            in_game,
            avatar_path: None,
            unread_count: 0,
            has_offline_messages: false,
        };
        let mut list = vec![
            mk(1, "Zed", PersonaState::Offline, None),
            mk(2, "Bob", PersonaState::Online, None),
            mk(
                3,
                "Charlie",
                PersonaState::Online,
                Some(FriendGame {
                    appid: 730,
                    game_name: Some("CS2".into()),
                    lobby_id: Some(99),
                    server_ip: None,
                    connect_string: None,
                    rich_presence_status: None,
                    party_size: None,
                    extra_info: None,
                }),
            ),
            mk(4, "Alice", PersonaState::Away, None),
        ];
        list.sort_by_key(FriendInfo::sort_rank);
        let names: Vec<&str> = list.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["Charlie", "Alice", "Bob", "Zed"]);
    }

    #[test]
    fn dedupes_sent_messages_across_server_clock_skew() {
        let mut msgs = vec![
            ChatMessage {
                id: 1_000_000,
                friend_id: 76561198381225749,
                sender_id: 76561198874538346,
                outgoing: true,
                text: "test".into(),
                timestamp: 1797503667,
                invite: None,
            },
            ChatMessage {
                id: 2,
                friend_id: 76561198381225749,
                sender_id: 76561198874538346,
                outgoing: true,
                text: "test".into(),
                timestamp: 1797503680,
                invite: None,
            },
            ChatMessage {
                id: 3,
                friend_id: 76561198381225749,
                sender_id: 76561198381225749,
                outgoing: false,
                text: "AMOGUS".into(),
                timestamp: 1797503698,
                invite: None,
            },
        ];
        dedupe_chat_messages(&mut msgs);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].text, "test");
        assert_eq!(msgs[1].text, "AMOGUS");
    }
}
