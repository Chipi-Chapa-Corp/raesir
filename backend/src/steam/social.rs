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

    pub fn sort_rank(&self) -> (u8, String) {
        let bucket = if self.in_game.is_some() {
            0
        } else if self.state.is_online() {
            1
        } else {
            2
        };
        (bucket, self.display_name().to_lowercase())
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
    InviteReceived {
        invite: GameInvite,
    },
    ActionResult {
        request_id: u64,
        ok: bool,
        error: Option<String>,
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

pub fn format_local_hhmm(timestamp: u64) -> String {
    if timestamp == 0 {
        return String::new();
    }
    use chrono::{Local, TimeZone};
    Local
        .timestamp_opt(timestamp as i64, 0)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
        .unwrap_or_default()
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

struct SharedState {
    snapshot: SocialSnapshot,
    app_names: HashMap<u32, String>,
    notifications: Vec<SocialNotification>,
    pending_results: HashMap<u64, std::sync::mpsc::Sender<Result<(), String>>>,
    stdin: Option<ChildStdin>,
    child_pid: Option<u32>,
    history_path: PathBuf,
    next_local_msg_id: u64,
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
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        if let Some(friend) = guard
            .snapshot
            .friends
            .iter_mut()
            .find(|f| f.steam_id == friend_id)
        {
            if friend.unread_count > 0 || friend.has_offline_messages {
                friend.unread_count = 0;
                friend.has_offline_messages = false;
                changed = true;
            }
        }
        let _ = guard.send_cmd(&SocialCommand::ClearUnread { friend_id });
        let _ = guard.send_cmd(&SocialCommand::LoadHistory { friend_id });
        if changed {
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
        self.call_helper(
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
        guard
            .snapshot
            .chats
            .entry(friend_id)
            .or_default()
            .push(ChatMessage {
                id,
                friend_id,
                sender_id: me_id,
                outgoing: true,
                text: trimmed.to_owned(),
                timestamp: crate::util::unix_now(),
                invite: None,
            });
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
        let appinfo = root.join("appcache/appinfo.vdf");
        if let Ok(games) = crate::steam_ipc::catalog(&appinfo) {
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
                apply_event(&state, event);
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
                let duplicate = entry.iter().any(|existing| {
                    existing.outgoing == msg.outgoing
                        && existing.text == msg.text
                        && existing.timestamp.abs_diff(msg.timestamp) <= 2
                });
                if !duplicate {
                    entry.push(msg);
                }
            }
            entry.sort_by_key(|m| (m.timestamp, m.id));
            guard.save_chats();
            guard.bump();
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
        } => {
            if let Some(tx) = guard.pending_results.remove(&request_id) {
                let res = if ok {
                    Ok(())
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
            r#"[lobbyinvite appid="570" lobby="109775241000999999"][/lobbyinvite]"#,
            76561198000000002,
            "Sam",
            None,
            true,
            1700000001,
        )
        .unwrap();
        assert_eq!(bb.appid, 570);
        assert_eq!(bb.lobby_id, Some(109775241000999999));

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
}
