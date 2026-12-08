#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaPlayer {
    pub id: String,
    pub identity: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
}

pub fn active_player() -> Option<MediaPlayer> {
    #[cfg(target_os = "linux")]
    {
        linux::active_player()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn send_command(player_id: &str, command: MediaCommand) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::send_command(player_id, command)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (player_id, command);
        Err("Media controls require MPRIS on Linux or SMTC on Windows".into())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedValue;

    const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
    const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
    const MPRIS_ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
    const MPRIS_PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

    pub fn active_player() -> Option<MediaPlayer> {
        let conn = Connection::session().ok()?;
        let dbus = Proxy::new(
            &conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .ok()?;
        let names: Vec<String> = dbus.call("ListNames", &()).ok()?;
        let mut players: Vec<MediaPlayer> = names
            .into_iter()
            .filter(|n| n.starts_with(MPRIS_PREFIX))
            .filter_map(|bus| inspect_player(&conn, &bus))
            .collect();
        players.sort_by_key(|p| !p.playing);
        players.into_iter().next()
    }

    fn inspect_player(conn: &Connection, bus: &str) -> Option<MediaPlayer> {
        let root = Proxy::new(conn, bus, MPRIS_PATH, MPRIS_ROOT_IFACE).ok()?;
        let player = Proxy::new(conn, bus, MPRIS_PATH, MPRIS_PLAYER_IFACE).ok()?;
        let identity = root
            .get_property::<String>("Identity")
            .unwrap_or_else(|_| bus.trim_start_matches(MPRIS_PREFIX).to_owned());
        let status = player
            .get_property::<String>("PlaybackStatus")
            .unwrap_or_default();
        let playing = status == "Playing";
        let can_next = player.get_property::<bool>("CanGoNext").unwrap_or(true);
        let can_previous = player
            .get_property::<bool>("CanGoPrevious")
            .unwrap_or(true);
        let metadata: HashMap<String, OwnedValue> = player
            .get_property("Metadata")
            .unwrap_or_default();
        let title = metadata
            .get("xesam:title")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let artist = metadata
            .get("xesam:artist")
            .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
            .map(|list| list.join(", "))
            .unwrap_or_default();
        if title.is_empty() && !playing {
            return None;
        }
        Some(MediaPlayer {
            id: bus.to_owned(),
            identity,
            title,
            artist,
            playing,
            can_next,
            can_previous,
        })
    }

    pub fn send_command(player_id: &str, command: MediaCommand) -> Result<(), String> {
        let conn = Connection::session().map_err(|e| e.to_string())?;
        let player = Proxy::new(&conn, player_id, MPRIS_PATH, MPRIS_PLAYER_IFACE)
            .map_err(|e| e.to_string())?;
        let method = match command {
            MediaCommand::PlayPause => "PlayPause",
            MediaCommand::Next => "Next",
            MediaCommand::Previous => "Previous",
        };
        let _: () = player.call(method, &()).map_err(|e| e.to_string())?;
        Ok(())
    }
}
