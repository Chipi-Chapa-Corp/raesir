#![cfg(target_os = "linux")]

use std::{
    collections::HashMap,
    fs,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use zbus::{
    blocking::{Connection, MessageIterator, Proxy},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST_IFACE: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";

const TOKEN_FILE: &str = "replay-portal-token";

static REQ_COUNTER: AtomicU64 = AtomicU64::new(1);

pub struct PortalScreenCast {
    conn: Connection,
    session_handle: OwnedObjectPath,
    pub pipewire_fd: OwnedFd,
    pub node_id: u32,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl Drop for PortalScreenCast {
    fn drop(&mut self) {
        if let Ok(proxy) = Proxy::new(&self.conn, PORTAL_DEST, &self.session_handle, SESSION_IFACE)
        {
            let _: Result<(), _> = proxy.call("Close", &());
        }
    }
}

fn token_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOKEN_FILE)
}

fn load_restore_token(data_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(token_path(data_dir)).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn save_restore_token(data_dir: &Path, token: &str) {
    if token.trim().is_empty() {
        return;
    }
    let _ = fs::create_dir_all(data_dir);
    let _ = fs::write(token_path(data_dir), token.trim());
}

fn clear_restore_token(data_dir: &Path) {
    let _ = fs::remove_file(token_path(data_dir));
}

fn sender_segment(conn: &Connection) -> Result<String, String> {
    let name = conn
        .unique_name()
        .ok_or("D-Bus session connection has no unique name")?;
    Ok(name.as_str().trim_start_matches(':').replace('.', "_"))
}

fn next_token(prefix: &str) -> String {
    let n = REQ_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{n}", std::process::id())
}

fn request_path(sender: &str, token: &str) -> Result<OwnedObjectPath, String> {
    OwnedObjectPath::try_from(format!(
        "/org/freedesktop/portal/desktop/request/{sender}/{token}"
    ))
    .map_err(|e| e.to_string())
}

fn wait_portal_response(
    conn: &Connection,
    req_path: &OwnedObjectPath,
    call: impl FnOnce() -> Result<OwnedObjectPath, String>,
) -> Result<(u32, HashMap<String, OwnedValue>), String> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(PORTAL_DEST)
        .map_err(|e| e.to_string())?
        .interface(REQUEST_IFACE)
        .map_err(|e| e.to_string())?
        .member("Response")
        .map_err(|e| e.to_string())?
        .path(req_path.as_str())
        .map_err(|e| e.to_string())?
        .build();

    let mut stream = MessageIterator::for_match_rule(rule, conn, Some(16))
        .map_err(|e| format!("Could not subscribe to portal response: {e}"))?;

    let returned_path = call()?;
    let _ = returned_path;

    for msg in &mut stream {
        let msg = msg.map_err(|e| format!("Portal D-Bus error: {e}"))?;
        let header = msg.header();
        if header.path().map(|p| p.as_str()) == Some(req_path.as_str()) {
            let (code, results): (u32, HashMap<String, OwnedValue>) = msg
                .body()
                .deserialize()
                .map_err(|e| format!("Could not decode portal response: {e}"))?;
            return Ok((code, results));
        }
    }

    Err("ScreenCast portal closed before responding".into())
}

pub fn available() -> bool {
    let Ok(conn) = Connection::session() else {
        return false;
    };
    let Ok(proxy) = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, SCREENCAST_IFACE) else {
        return false;
    };
    proxy.get_property::<u32>("version").is_ok()
}

pub fn open_screencast(data_dir: &Path) -> Result<PortalScreenCast, String> {
    let conn = Connection::session()
        .map_err(|e| format!("Could not connect to session D-Bus for screen capture: {e}"))?;
    let sender = sender_segment(&conn)?;
    let proxy = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, SCREENCAST_IFACE)
        .map_err(|e| format!("ScreenCast portal unavailable: {e}"))?;

    let create_token = next_token("raesir_create");
    let session_token = next_token("raesir_sess");
    let create_req_path = request_path(&sender, &create_token)?;

    let (code, results) = wait_portal_response(&conn, &create_req_path, || {
        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("handle_token", Value::from(create_token.as_str()));
        opts.insert("session_handle_token", Value::from(session_token.as_str()));
        proxy
            .call::<_, _, OwnedObjectPath>("CreateSession", &(opts,))
            .map_err(|e| format!("ScreenCast CreateSession failed: {e}"))
    })?;
    if code != 0 {
        return Err(format!("ScreenCast CreateSession was rejected (code {code})"));
    }

    let session_str: String = results
        .get("session_handle")
        .and_then(|v| v.downcast_ref::<String>().ok())
        .ok_or("ScreenCast CreateSession returned no session_handle")?;
    let session_handle =
        OwnedObjectPath::try_from(session_str).map_err(|e| e.to_string())?;

    let saved_token = load_restore_token(data_dir);
    let select_token = next_token("raesir_select");
    let select_req_path = request_path(&sender, &select_token)?;
    let (code, _) = wait_portal_response(&conn, &select_req_path, || {
        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("handle_token", Value::from(select_token.as_str()));
        opts.insert("types", Value::from(1u32)); // Monitor
        opts.insert("multiple", Value::from(false));
        opts.insert("cursor_mode", Value::from(2u32)); // Embedded cursor
        opts.insert("persist_mode", Value::from(2u32)); // Persist until revoked
        if let Some(tok) = saved_token.as_deref() {
            opts.insert("restore_token", Value::from(tok));
        }
        proxy
            .call::<_, _, OwnedObjectPath>("SelectSources", &(&session_handle, opts))
            .map_err(|e| format!("ScreenCast SelectSources failed: {e}"))
    })?;
    if code != 0 {
        return Err(format!("ScreenCast SelectSources was rejected (code {code})"));
    }

    let start_token = next_token("raesir_start");
    let start_req_path = request_path(&sender, &start_token)?;
    let (code, results) = wait_portal_response(&conn, &start_req_path, || {
        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("handle_token", Value::from(start_token.as_str()));
        proxy
            .call::<_, _, OwnedObjectPath>("Start", &(&session_handle, "", opts))
            .map_err(|e| format!("ScreenCast Start failed: {e}"))
    })?;
    if code == 1 {
        return Err("Screen capture permission was cancelled".into());
    }
    if code != 0 {
        if saved_token.is_some() {
            clear_restore_token(data_dir);
        }
        return Err(format!("ScreenCast Start failed (code {code})"));
    }

    if let Some(new_token) = results
        .get("restore_token")
        .and_then(|v| v.downcast_ref::<String>().ok())
    {
        save_restore_token(data_dir, &new_token);
    }

    let streams_val = results
        .get("streams")
        .ok_or("ScreenCast returned no streams")?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = streams_val
        .clone()
        .try_into()
        .map_err(|e| format!("Could not parse ScreenCast streams: {e}"))?;
    let (node_id, props) = streams
        .into_iter()
        .next()
        .ok_or("ScreenCast returned an empty stream list")?;

    let (width, height) = props
        .get("size")
        .and_then(|v| <(i32, i32)>::try_from(v.clone()).ok())
        .map(|(w, h)| (u32::try_from(w).ok(), u32::try_from(h).ok()))
        .unwrap_or((None, None));

    let empty: HashMap<&str, Value<'_>> = HashMap::new();
    let fd: zbus::zvariant::OwnedFd = proxy
        .call("OpenPipeWireRemote", &(&session_handle, empty))
        .map_err(|e| format!("ScreenCast OpenPipeWireRemote failed: {e}"))?;
    let pipewire_fd: OwnedFd = fd.into();

    Ok(PortalScreenCast {
        conn,
        session_handle,
        pipewire_fd,
        node_id,
        width,
        height,
    })
}
