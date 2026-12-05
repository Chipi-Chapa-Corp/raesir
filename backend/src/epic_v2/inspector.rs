use crate::epic_v2::{self, LauncherInstall};
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};

const LIMIT: usize = 8 * 1024 * 1024;
const RPC_TIMEOUT: Duration = Duration::from_secs(6);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);

static INSPECTOR_PORT: Mutex<Option<u16>> = Mutex::new(None);

fn reserve_port() -> Result<u16, String> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("Could not reserve local inspector port: {err}"))?;
    Ok(listener
        .local_addr()
        .map_err(|err| format!("Could not read local inspector port: {err}"))?
        .port())
}

fn extract_websocket_path(html: &str) -> Option<String> {
    if !html.contains("tauri://localhost") {
        return None;
    }
    let marker = "/socket/";
    let start = html.find(marker)?;
    let rest = &html[start..];
    let end = rest.find("/WebPage")? + "/WebPage".len();
    let candidate = &rest[..end];
    let valid = candidate
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_'));
    valid.then(|| candidate.to_owned())
}

fn find_websocket_path(port: u16) -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let html = client
        .get(format!("http://127.0.0.1:{port}/"))
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .ok()?;
    extract_websocket_path(&html)
}

pub struct Session {
    socket: WebSocket<TcpStream>,
    target_id: String,
    outer_id: u64,
    inner_id: u64,
}

impl Session {
    pub fn connect(port: u16) -> Result<Self, String> {
        let path = find_websocket_path(port)
            .ok_or("Epic Games Launcher v2 inspector target is not ready")?;
        let url = format!("ws://127.0.0.1:{port}{path}");
        let stream = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_secs(2),
        )
        .map_err(|_| "Could not connect to Epic Games Launcher v2 inspector".to_owned())?;
        stream
            .set_read_timeout(Some(RPC_TIMEOUT))
            .map_err(|_| "Could not configure inspector socket".to_owned())?;
        stream
            .set_write_timeout(Some(RPC_TIMEOUT))
            .map_err(|_| "Could not configure inspector socket".to_owned())?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(LIMIT))
            .max_frame_size(Some(LIMIT));
        let (socket, _) = tungstenite::client::client_with_config(url, stream, Some(config))
            .map_err(|_| "Could not open Epic Games Launcher v2 inspector WebSocket".to_owned())?;
        let mut session = Self {
            socket,
            target_id: String::new(),
            outer_id: 0,
            inner_id: 0,
        };
        session.discover_target()?;
        Ok(session)
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        let text = serde_json::to_string(value).map_err(|_| "Inspector encode error")?;
        self.socket
            .send(Message::Text(text.into()))
            .map_err(|_| "Inspector send error".into())
    }

    fn receive(&mut self, deadline: Instant) -> Result<Value, String> {
        while Instant::now() < deadline {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            let _ = self.socket.get_mut().set_read_timeout(Some(remaining));
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    return serde_json::from_str(&text)
                        .map_err(|_| "Inspector decode error".into());
                }
                Ok(Message::Ping(_)) => {
                    let _ = self.socket.flush();
                }
                Ok(Message::Pong(_)) => {}
                _ => return Err("Inspector connection closed".into()),
            }
        }
        Err("Inspector request timed out".into())
    }

    fn discover_target(&mut self) -> Result<(), String> {
        self.outer_id += 1;
        let id = self.outer_id;
        self.send(&json!({"id": id, "method": "Target.exists"}))?;
        let deadline = Instant::now() + RPC_TIMEOUT;
        while Instant::now() < deadline {
            let msg = self.receive(deadline)?;
            if msg.get("method").and_then(Value::as_str) == Some("Target.targetCreated")
                && msg.pointer("/params/targetInfo/type").and_then(Value::as_str) == Some("page")
                && let Some(tid) = msg
                    .pointer("/params/targetInfo/targetId")
                    .and_then(Value::as_str)
            {
                self.target_id = tid.to_owned();
                return Ok(());
            }
        }
        Err("Could not find Epic Games Launcher v2 page target".into())
    }

    pub fn eval_string(&mut self, expression: &str) -> Result<String, String> {
        self.outer_id += 1;
        self.inner_id += 1;
        let outer = self.outer_id;
        let inner = self.inner_id;
        let inner_msg = json!({
            "id": inner,
            "method": "Runtime.evaluate",
            "params": {
                "expression": expression,
                "returnByValue": true
            }
        });
        self.send(&json!({
            "id": outer,
            "method": "Target.sendMessageToTarget",
            "params": {
                "targetId": self.target_id,
                "message": inner_msg.to_string()
            }
        }))?;
        let deadline = Instant::now() + RPC_TIMEOUT;
        while Instant::now() < deadline {
            let msg = self.receive(deadline)?;
            if msg.get("method").and_then(Value::as_str) != Some("Target.dispatchMessageFromTarget")
            {
                continue;
            }
            let Some(raw) = msg.pointer("/params/message").and_then(Value::as_str) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            if parsed.get("id").and_then(Value::as_u64) != Some(inner) {
                continue;
            }
            if parsed.pointer("/result/wasThrown").and_then(Value::as_bool) == Some(true) {
                return Err("Epic Games Launcher v2 evaluation threw an error".into());
            }
            if let Some(val) = parsed.pointer("/result/result/value") {
                return Ok(match val {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                });
            }
            return Ok(String::new());
        }
        Err("Epic Games Launcher v2 evaluation timed out".into())
    }

    pub fn hide_window(&mut self) {
        let _ = self.eval_string(
            "(() => { try { window.__TAURI_INTERNALS__.invoke('plugin:window|hide', { label: 'main' }); } catch (_) {} return 'ok'; })()",
        );
    }
}

pub fn ensure_hidden_session(custom_path: Option<&Path>) -> Result<Session, String> {
    if let Some(port) = *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner())
        && let Ok(mut session) = Session::connect(port)
    {
        session.hide_window();
        return Ok(session);
    }

    let launcher = epic_v2::discover_launcher(custom_path).ok_or(
        "Epic Games Launcher v2 is not installed. Install it from Settings -> Providers.",
    )?;
    if epic_v2::downloads::live_api(custom_path).is_some() {
        return Err("Epic Games Launcher v2 is already running without Raesir background control. Close it and retry to sign in in your browser.".into());
    }
    let port = reserve_port()?;
    spawn_hidden(&launcher, port)?;

    let deadline = Instant::now() + STARTUP_TIMEOUT;
    let mut session = None;
    while Instant::now() < deadline {
        if let Ok(mut s) = Session::connect(port) {
            s.hide_window();
            session = Some(s);
            break;
        }
        thread::sleep(Duration::from_millis(120));
    }
    let mut session = session.ok_or("Epic Games Launcher v2 did not become ready in time")?;
    *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);

    // Wait briefly until Tauri internals are mounted, keeping the window hidden.
    let ready_deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < ready_deadline {
        session.hide_window();
        if session
            .eval_string("typeof window.__TAURI_INTERNALS__?.invoke === 'function' ? 'ready' : 'wait'")
            .is_ok_and(|s| s == "ready")
        {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    session.hide_window();
    Ok(session)
}

pub fn spawn_hidden(launcher: &LauncherInstall, port: u16) -> Result<(), String> {
    let server = format!("127.0.0.1:{port}");
    let _child = epic_v2::spawn_launcher_with_env(
        launcher,
        &["-debugtools", "--autostart"],
        &[("WEBKIT_INSPECTOR_HTTP_SERVER", &server)],
    )?;
    Ok(())
}

pub fn browser_sign_in(custom_path: Option<&Path>) -> Result<bool, String> {
    let mut session = ensure_hidden_session(custom_path)?;

    let init_js = r#"(() => {
        window.__raesirAuthState = 'pending';
        window.__raesirAuthUrl = null;
        const start = async () => {
            try {
                try { await window.__TAURI_INTERNALS__.invoke('plugin:window|hide', { label: 'main' }); } catch (_) {}
                const st = await window.__TAURI_INTERNALS__.invoke('auth_get_state');
                if (st && st.authenticationStatus === 'authenticated') {
                    try { await window.__TAURI_INTERNALS__.invoke('auth_sign_out'); } catch (_) {}
                }
                const ch = '__CHANNEL__:' + window.__TAURI_INTERNALS__.transformCallback((payload) => {
                    if (payload && typeof payload.message === 'string') {
                        window.__raesirAuthUrl = payload.message;
                    }
                });
                const res = await window.__TAURI_INTERNALS__.invoke('auth_sign_in_browser', {
                    createAccount: false,
                    pageStrings: {
                        lang: 'en',
                        successHeading: 'Signed in to Epic Games',
                        successBody: 'You can close this tab and return to Raesir.',
                        errorHeading: 'Epic Games sign-in failed',
                        errorBody: 'Return to Raesir and try signing in again.'
                    },
                    signInLink: ch
                });
                try { await window.__TAURI_INTERNALS__.invoke('plugin:window|hide', { label: 'main' }); } catch (_) {}
                try { await window.__TAURI_INTERNALS__.invoke('get_library_full_bundle'); } catch (_) {}
                window.__raesirAuthState = 'ok:' + JSON.stringify(res || {});
            } catch (e) {
                const msg = typeof e === 'string' ? e : (e && e.message ? e.message : JSON.stringify(e));
                window.__raesirAuthState = 'err:' + msg;
            }
        };
        start();
        return 'started';
    })()"#;

    session.eval_string(init_js)?;

    let deadline = Instant::now() + Duration::from_secs(600);
    let mut rehide_ticks = 0u32;
    while Instant::now() < deadline {
        if rehide_ticks < 20 || rehide_ticks.is_multiple_of(8) {
            session.hide_window();
        }
        rehide_ticks += 1;
        let state = match session.eval_string("window.__raesirAuthState || 'pending'") {
            Ok(state) => state,
            Err(_) => return Ok(false),
        };
        if state.starts_with("ok:") {
            session.hide_window();
            thread::sleep(Duration::from_millis(800));
            return Ok(true);
        }
        if let Some(err) = state.strip_prefix("err:") {
            let lower = err.to_ascii_lowercase();
            if lower.contains("cancel") || lower.contains("denied") || lower.contains("timed out") {
                return Ok(false);
            }
            return Err(format!("Epic Games sign-in failed: {err}"));
        }
        thread::sleep(Duration::from_millis(350));
    }
    let _ = session.eval_string(
        "(() => { try { window.__TAURI_INTERNALS__.invoke('auth_cancel_browser_sign_in', { source: 'user' }); } catch (_) {} return 'ok'; })()",
    );
    Ok(false)
}

pub fn sign_out() -> bool {
    let Some(port) = *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner()) else {
        return false;
    };
    let Ok(mut session) = Session::connect(port) else {
        return false;
    };
    let _ = session.eval_string(
        "(() => { try { window.__TAURI_INTERNALS__.invoke('auth_sign_out'); } catch (_) {} return 'ok'; })()",
    );
    thread::sleep(Duration::from_millis(250));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_webkit_inspector_socket_only_for_tauri_origin() {
        let html = r#"<div class="targeturl">tauri://localhost</div><input onclick="window.open('Main.html?ws=' + window.location.host + '/socket/1/1/WebPage', '_blank')">"#;
        assert_eq!(
            extract_websocket_path(html).as_deref(),
            Some("/socket/1/1/WebPage")
        );
        let foreign = r#"<div class="targeturl">https://example.com</div><input onclick="/socket/1/1/WebPage">"#;
        assert_eq!(extract_websocket_path(foreign), None);
    }
}
