use crate::epic_v2::{self, LauncherInstall};
use serde_json::{Value, json};
use std::{
    fs,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};

const LIMIT: usize = 8 * 1024 * 1024;
const RPC_TIMEOUT: Duration = Duration::from_secs(6);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);

static INSPECTOR_PORT: Mutex<Option<u16>> = Mutex::new(None);

#[derive(Debug, PartialEq, Eq)]
enum RunningLauncher {
    NotRunning,
    WithInspector(u16),
    WithoutInspector,
}

fn parse_inspector_port(value: &str) -> Option<u16> {
    let trimmed = value.trim();
    if let Ok(port) = trimmed.parse::<u16>()
        && port > 0
    {
        return Some(port);
    }
    let (_, port_str) = trimmed.rsplit_once(':')?;
    let port = port_str.parse::<u16>().ok()?;
    (port > 0).then_some(port)
}

fn parse_inspector_port_from_environ(environ: &[u8]) -> Option<u16> {
    environ
        .split(|&b| b == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .find_map(|entry| entry.strip_prefix("WEBKIT_INSPECTOR_HTTP_SERVER="))
        .and_then(parse_inspector_port)
}

fn read_port_file(path: &Path) -> Option<u16> {
    let text = fs::read_to_string(path).ok()?;
    parse_inspector_port(&text)
}

fn write_port_file(path: &Path, port: u16) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, port.to_string());
}

fn load_saved_port() -> Option<u16> {
    read_port_file(&epic_v2::inspector_port_file()?)
}

fn save_port(port: u16) {
    *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);
    if let Some(path) = epic_v2::inspector_port_file() {
        write_port_file(&path, port);
    }
}

#[cfg(target_os = "linux")]
fn scan_proc_for_launcher() -> RunningLauncher {
    let Ok(entries) = fs::read_dir("/proc") else {
        return RunningLauncher::NotRunning;
    };
    let mut found_without_port = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str() else {
            continue;
        };
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dir = entry.path();
        let Ok(comm) = fs::read_to_string(dir.join("comm")) else {
            continue;
        };
        if !comm.trim().starts_with("EpicGamesLaunch") {
            continue;
        }
        if let Ok(environ) = fs::read(dir.join("environ"))
            && let Some(port) = parse_inspector_port_from_environ(&environ)
        {
            return RunningLauncher::WithInspector(port);
        }
        found_without_port = true;
    }
    if found_without_port {
        RunningLauncher::WithoutInspector
    } else {
        RunningLauncher::NotRunning
    }
}

#[cfg(target_os = "linux")]
fn discover_running_launcher() -> RunningLauncher {
    if epic_v2::in_flatpak() {
        let script = r#"
found=0
for d in /proc/[0-9]*; do
    [ -r "$d/comm" ] || continue
    case "$(cat "$d/comm" 2>/dev/null)" in
        EpicGamesLaunch*)
            found=1
            if [ -r "$d/environ" ]; then
                val=$(tr '\0' '\n' < "$d/environ" 2>/dev/null | sed -n 's/^WEBKIT_INSPECTOR_HTTP_SERVER=//p' | head -n1)
                if [ -n "$val" ]; then
                    printf 'port:%s\n' "$val"
                    exit 0
                fi
            fi
            ;;
    esac
done
if [ "$found" -eq 1 ]; then
    printf 'running\n'
fi
"#;
        let Ok(output) = Command::new("/app/bin/host-command")
            .args(["sh", "-c", script])
            .output()
        else {
            return RunningLauncher::NotRunning;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let line = stdout.trim();
        if let Some(rest) = line.strip_prefix("port:")
            && let Some(port) = parse_inspector_port(rest)
        {
            return RunningLauncher::WithInspector(port);
        }
        if line == "running" {
            return RunningLauncher::WithoutInspector;
        }
        return RunningLauncher::NotRunning;
    }
    scan_proc_for_launcher()
}

#[cfg(not(target_os = "linux"))]
fn discover_running_launcher() -> RunningLauncher {
    RunningLauncher::NotRunning
}

fn reserve_port() -> Result<u16, String> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("Could not reserve local inspector port: {err}"))?;
    Ok(listener
        .local_addr()
        .map_err(|err| format!("Could not read local inspector port: {err}"))?
        .port())
}

fn extract_websocket_path_for(html: &str, origin_needle: &str) -> Option<String> {
    let marker = "/socket/";
    let suffix = "/WebPage";
    let mut rows = html.split("<tr");
    let _header = rows.next();
    let mut saw_row = false;
    for row in rows {
        saw_row = true;
        if !row.contains(origin_needle) {
            continue;
        }
        let start = row.find(marker)?;
        let rest = &row[start..];
        let end = rest.find(suffix)? + suffix.len();
        let candidate = &rest[..end];
        let valid = candidate
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_'));
        if valid {
            return Some(candidate.to_owned());
        }
    }
    if saw_row || !html.contains(origin_needle) {
        return None;
    }
    let start = html.find(marker)?;
    let rest = &html[start..];
    let end = rest.find(suffix)? + suffix.len();
    let candidate = &rest[..end];
    let valid = candidate
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_'));
    valid.then(|| candidate.to_owned())
}

fn find_websocket_path(port: u16) -> Option<String> {
    find_websocket_path_for(port, "tauri://localhost")
}

fn find_websocket_path_for(port: u16, origin_needle: &str) -> Option<String> {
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
    extract_websocket_path_for(&html, origin_needle)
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
        Self::connect_path(port, &path)
    }

    pub fn connect_path(port: u16, path: &str) -> Result<Self, String> {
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
            "(() => { try { window.__TAURI_INTERNALS__.invoke('plugin:window|hide', { label: 'main' }); } catch (_) {} try { window.__TAURI_INTERNALS__.invoke('plugin:window|hide', { label: 'toast-window' }); } catch (_) {} return 'ok'; })()",
        );
    }

    pub fn suppress_toasts(&mut self) {
        let _ = self.eval_string(
            "(() => { try { window.__TAURI_INTERNALS__.invoke('patch_settings', { patch: { enableNotifications: false } }); } catch (_) {} try { window.__TAURI_INTERNALS__.invoke('plugin:window|hide', { label: 'toast-window' }); } catch (_) {} return 'ok'; })()",
        );
    }

    pub fn keep_hidden_briefly(mut self) {
        thread::spawn(move || {
            for _ in 0..8 {
                thread::sleep(Duration::from_millis(300));
                self.hide_window();
            }
        });
    }
}

pub fn ensure_hidden_session(custom_path: Option<&Path>) -> Result<Session, String> {
    ensure_hidden_session_state(custom_path).map(|(session, _)| session)
}

pub fn ensure_hidden_session_state(custom_path: Option<&Path>) -> Result<(Session, bool), String> {
    let mem_port = *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(port) = mem_port
        && let Ok(mut session) = Session::connect(port)
    {
        session.hide_window();
        session.suppress_toasts();
        return Ok((session, true));
    }

    if let Some(port) = load_saved_port()
        && Some(port) != mem_port
        && let Ok(mut session) = Session::connect(port)
    {
        *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);
        session.hide_window();
        session.suppress_toasts();
        return Ok((session, true));
    }

    match discover_running_launcher() {
        RunningLauncher::WithInspector(port) => {
            if let Ok(mut session) = Session::connect(port) {
                save_port(port);
                session.hide_window();
                session.suppress_toasts();
                return Ok((session, true));
            }
            return Err(
                "Epic Games Launcher v2 is already running and its background inspector did not respond. Close it and retry."
                    .into(),
            );
        }
        RunningLauncher::WithoutInspector => {
            return Err(
                "Epic Games Launcher v2 is already running without Raesir background control. Close it and retry."
                    .into(),
            );
        }
        RunningLauncher::NotRunning => {}
    }

    let launcher = epic_v2::discover_launcher(custom_path).ok_or(
        "Epic Games Launcher v2 is not installed. Install it from Settings -> Providers.",
    )?;
    if epic_v2::downloads::live_api(custom_path).is_some() {
        return Err("Epic Games Launcher v2 is already running without Raesir background control. Close it and retry.".into());
    }
    let port = reserve_port()?;
    save_port(port);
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
    save_port(port);

    // Wait until Tauri internals are mounted and main-window:ready settles,
    // keeping the window hidden so the full launcher UI never flashes.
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
    let settle_deadline = Instant::now() + Duration::from_millis(2000);
    while Instant::now() < settle_deadline {
        session.hide_window();
        thread::sleep(Duration::from_millis(120));
    }
    session.suppress_toasts();
    Ok((session, false))
}

pub fn install_game(
    custom_path: Option<&Path>,
    sandbox_id: &str,
    item_id: &str,
    artifact_id: &str,
    install_dir: &str,
) -> Result<(), String> {
    let mut session = ensure_hidden_session(custom_path)?;
    session.suppress_toasts();
    let ns_json = serde_json::to_string(sandbox_id).map_err(|_| "Invalid Epic sandbox ID")?;
    let item_json = serde_json::to_string(item_id).map_err(|_| "Invalid Epic item ID")?;
    let app_json = serde_json::to_string(artifact_id).map_err(|_| "Invalid Epic app name")?;
    let dir_json = serde_json::to_string(install_dir).map_err(|_| "Invalid install directory")?;
    let script = format!(
        r#"(() => {{
            window.__raesirInstallState = 'pending';
            (async () => {{
                try {{
                    await window.__TAURI_INTERNALS__.invoke('install_game', {{
                        appId: {{ namespaceId: {ns_json}, itemId: {item_json}, appName: {app_json} }},
                        installPath: {dir_json},
                        selectedTags: null,
                        secondaryActions: null,
                        operationId: null,
                        surface: 'library'
                    }});
                    window.__raesirInstallState = 'ok';
                }} catch (e) {{
                    const msg = typeof e === 'string'
                        ? e
                        : (e && typeof e === 'object' && e.message)
                            ? String(e.message)
                            : JSON.stringify(e);
                    window.__raesirInstallState = 'err:' + msg;
                }}
            }})();
            return 'started';
        }})()"#
    );
    session.eval_string(&script)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        session.hide_window();
        let state = session
            .eval_string("window.__raesirInstallState || 'pending'")
            .unwrap_or_else(|_| "err:Epic Games Launcher v2 connection closed".into());
        if state == "ok" {
            session.keep_hidden_briefly();
            return Ok(());
        }
        if let Some(err) = state.strip_prefix("err:") {
            let lower = err.to_ascii_lowercase();
            if lower.contains("auth") || lower.contains("not_authenticated") {
                return Err(crate::steam_control::Error::EpicV2SignInRequired.message().into());
            }
            return Err(format!("Epic Games Launcher v2: {err}"));
        }
        thread::sleep(Duration::from_millis(120));
    }
    Err("Epic Games Launcher v2 install request timed out".into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchOutcome {
    Launched,
    ProtonRuntimeMissing(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtonInstallProgress {
    pub version: Option<String>,
    pub phase: String,
    pub downloaded: Option<u64>,
    pub total: Option<u64>,
}

fn parse_launch_result(raw: &str) -> Result<LaunchOutcome, String> {
    let payload: Value =
        serde_json::from_str(raw).map_err(|_| "Epic Games Launcher v2 returned an invalid launch response".to_owned())?;
    if payload.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(LaunchOutcome::Launched);
    }
    let code = payload
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let message = payload
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Launch failed")
        .trim();
    let lower_code = code.to_ascii_lowercase();
    let lower_msg = message.to_ascii_lowercase();
    if lower_code == "proton_runtime_missing" || lower_msg.contains("proton runtime missing") {
        return Ok(LaunchOutcome::ProtonRuntimeMissing(message.to_owned()));
    }
    if lower_code.contains("auth")
        || lower_code.contains("not_authenticated")
        || lower_msg.contains("not authenticated")
    {
        return Err(crate::steam_control::Error::EpicV2SignInRequired.message().into());
    }
    Err(format!("Epic Games Launcher v2: {message}"))
}

fn parse_proton_progress(raw: &str) -> Option<ProtonInstallProgress> {
    let payload: Value = serde_json::from_str(raw).ok()?;
    let phase = payload
        .get("phase")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_owned();
    let version = payload
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let downloaded = payload.get("downloaded").and_then(Value::as_u64);
    let total = payload
        .get("total")
        .and_then(Value::as_u64)
        .filter(|&v| v > 0);
    Some(ProtonInstallProgress {
        version,
        phase,
        downloaded,
        total,
    })
}

pub fn launch_game(
    custom_path: Option<&Path>,
    namespace: &str,
    item_id: &str,
    app_name: &str,
) -> Result<LaunchOutcome, String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Game actions are disabled in this diagnostic profile.".into());
    }
    let mut session = ensure_hidden_session(custom_path)?;
    session.hide_window();
    let ns_json = serde_json::to_string(namespace).map_err(|_| "Invalid namespace")?;
    let item_json = serde_json::to_string(item_id).map_err(|_| "Invalid item id")?;
    let app_json = serde_json::to_string(app_name).map_err(|_| "Invalid app name")?;
    let script = format!(
        r#"(() => {{
            window.__raesirLaunchState = 'pending';
            (async () => {{
                try {{
                    await window.__TAURI_INTERNALS__.invoke('launch_game', {{
                        appId: {{ namespaceId: {ns_json}, itemId: {item_json}, appName: {app_json} }},
                        extraLaunchOptionId: null,
                        catalogRefresh: null,
                        prereqChoice: null,
                        playOffline: false
                    }});
                    window.__raesirLaunchState = JSON.stringify({{ ok: true }});
                }} catch (e) {{
                    const code = (e && typeof e === 'object' && e.code) ? String(e.code) : '';
                    const message = typeof e === 'string'
                        ? e
                        : (e && typeof e === 'object' && e.message)
                            ? String(e.message)
                            : JSON.stringify(e);
                    window.__raesirLaunchState = JSON.stringify({{ ok: false, code, message }});
                }}
            }})();
            return 'started';
        }})()"#
    );
    session.eval_string(&script)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        session.hide_window();
        let state = session
            .eval_string("window.__raesirLaunchState || 'pending'")
            .unwrap_or_else(|_| {
                r#"{"ok":false,"code":"","message":"Epic Games Launcher v2 connection closed"}"#
                    .into()
            });
        if state != "pending" {
            let outcome = parse_launch_result(&state);
            if matches!(outcome, Ok(LaunchOutcome::Launched)) {
                session.keep_hidden_briefly();
            }
            return outcome;
        }
        thread::sleep(Duration::from_millis(120));
    }
    Err("Epic Games Launcher v2 launch request timed out".into())
}

pub fn install_proton_runtime(
    custom_path: Option<&Path>,
    namespace: &str,
    item_id: &str,
    app_name: &str,
    mut on_progress: impl FnMut(ProtonInstallProgress),
) -> Result<String, String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Game actions are disabled in this diagnostic profile.".into());
    }
    let mut session = ensure_hidden_session(custom_path)?;
    session.hide_window();
    let ns_json = serde_json::to_string(namespace).map_err(|_| "Invalid namespace")?;
    let item_json = serde_json::to_string(item_id).map_err(|_| "Invalid item id")?;
    let app_json = serde_json::to_string(app_name).map_err(|_| "Invalid app name")?;
    let script = format!(
        r#"(() => {{
        window.__raesirProtonState = 'pending';
        window.__raesirProtonProgress = '';
        const internals = window.__TAURI_INTERNALS__;
        let unlistenId = null;
        const cleanup = () => {{
            if (unlistenId !== null) {{
                const id = unlistenId;
                unlistenId = null;
                internals.invoke('plugin:event|unlisten', {{
                    event: 'proton-install-progress-event',
                    eventId: id
                }}).catch(() => {{}});
            }}
        }};
        (async () => {{
            try {{
                const cb = internals.transformCallback((ev) => {{
                    if (ev && ev.payload && typeof ev.payload === 'object') {{
                        window.__raesirProtonProgress = JSON.stringify(ev.payload);
                    }}
                }});
                try {{
                    unlistenId = await internals.invoke('plugin:event|listen', {{
                        event: 'proton-install-progress-event',
                        target: {{ kind: 'Any' }},
                        handler: cb
                    }});
                }} catch (_) {{}}
                const version = await internals.invoke('install_proton_runtime', {{
                    appId: {{ namespaceId: {ns_json}, itemId: {item_json}, appName: {app_json} }}
                }});
                cleanup();
                window.__raesirProtonState = 'ok:' + String(version || '');
            }} catch (e) {{
                cleanup();
                const msg = typeof e === 'string'
                    ? e
                    : (e && typeof e === 'object' && e.message)
                        ? String(e.message)
                        : JSON.stringify(e);
                window.__raesirProtonState = 'err:' + msg;
            }}
        }})();
        return 'started';
    }})()"#
    );
    session.eval_string(&script)?;
    let deadline = Instant::now() + Duration::from_secs(900);
    let mut last_progress = String::new();
    while Instant::now() < deadline {
        session.hide_window();
        if let Ok(raw_progress) = session.eval_string("window.__raesirProtonProgress || ''")
            && !raw_progress.is_empty()
            && raw_progress != last_progress
        {
            if let Some(parsed) = parse_proton_progress(&raw_progress) {
                on_progress(parsed);
            }
            last_progress = raw_progress;
        }
        let state = session
            .eval_string("window.__raesirProtonState || 'pending'")
            .unwrap_or_else(|_| "err:Epic Games Launcher v2 connection closed".into());
        if let Some(version) = state.strip_prefix("ok:") {
            return Ok(version.trim().to_owned());
        }
        if let Some(err) = state.strip_prefix("err:") {
            return Err(format!("Epic Games Launcher v2: {err}"));
        }
        thread::sleep(Duration::from_millis(250));
    }
    Err("Epic Games Launcher v2 Proton runtime installation timed out".into())
}

pub fn restart_hidden_session(
    session: &mut Session,
    custom_path: Option<&Path>,
) -> Result<Session, String> {
    let _ = session.eval_string(
        "(() => { window.__raesirVis = 'pending'; window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label: 'main' }).then((v) => { window.__raesirVis = v ? 'visible' : 'hidden'; }).catch(() => { window.__raesirVis = 'hidden'; }); return 'ok'; })()",
    );
    let vis_deadline = Instant::now() + Duration::from_millis(800);
    let mut visible = false;
    while Instant::now() < vis_deadline {
        if let Ok(state) = session.eval_string("window.__raesirVis || 'pending'")
            && state != "pending"
        {
            visible = state == "visible";
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if visible {
        return Err(
            "Epic Games Launcher v2's local API is out of sync. Close Epic Games Launcher and retry."
                .into(),
        );
    }
    let old_port = *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner());
    let _ = session.eval_string(
        "(() => { try { window.__TAURI_INTERNALS__.invoke('quit_app'); } catch (_) {} return 'ok'; })()",
    );
    *INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let exit_deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < exit_deadline {
        let port_dead = old_port.is_none_or(|p| Session::connect(p).is_err());
        if port_dead && discover_running_launcher() == RunningLauncher::NotRunning {
            break;
        }
        thread::sleep(Duration::from_millis(150));
    }
    ensure_hidden_session(custom_path)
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
    let port = (*INSPECTOR_PORT.lock().unwrap_or_else(|e| e.into_inner()))
        .or_else(load_saved_port)
        .or_else(|| match discover_running_launcher() {
            RunningLauncher::WithInspector(port) => Some(port),
            _ => None,
        });
    let Some(port) = port else {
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

fn close_stale_checkout_overlay(port: u16) {
    let Some(path) = find_websocket_path_for(port, "launcher.store.epicgames.com") else {
        return;
    };
    let Ok(mut checkout_session) = Session::connect_path(port, &path) else {
        return;
    };
    let _ = checkout_session.eval_string(
        "(() => { try { window.ue?.purchaseflow?.requestclose?.('UserCanceled'); } catch (_) {} return 'ok'; })()",
    );
    thread::sleep(Duration::from_millis(250));
}

pub fn checkout_offer(
    custom_path: Option<&Path>,
    namespace: &str,
    offer_id: &str,
) -> Result<bool, String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("Checkout is disabled in this diagnostic profile.".into());
    }
    let namespace = namespace.trim();
    let offer_id = offer_id.trim();
    if namespace.is_empty() || offer_id.is_empty() {
        return Err("Epic Games offer metadata is incomplete.".into());
    }
    let mut main_session = ensure_hidden_session(custom_path)?;
    let port = INSPECTOR_PORT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ok_or("Epic Games Launcher v2 inspector port is unavailable")?;
    close_stale_checkout_overlay(port);

    main_session.eval_string(&build_checkout_prepare_script())?;
    let prep_deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if Instant::now() >= prep_deadline {
            cleanup_checkout_host(&mut main_session);
            return Err("Epic Games checkout host did not become ready in time.".into());
        }
        let state = main_session
            .eval_string("window.__raesirCheckoutPrep || 'pending'")
            .unwrap_or_else(|_| "err:Inspector connection closed".into());
        if state == "ready" {
            break;
        }
        if let Some(err) = state.strip_prefix("err:") {
            cleanup_checkout_host(&mut main_session);
            return Err(err.to_owned());
        }
        main_session.hide_window();
        thread::sleep(Duration::from_millis(180));
    }

    let store_deadline = Instant::now() + Duration::from_secs(15);
    let mut store_path = None;
    while Instant::now() < store_deadline {
        main_session.hide_window();
        if let Some(path) = find_websocket_path_for(port, "store.epicgames.com") {
            store_path = Some(path);
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let Some(store_path) = store_path else {
        cleanup_checkout_host(&mut main_session);
        return Err("Epic Games store webview did not become ready in time.".into());
    };

    let mut store_session = match Session::connect_path(port, &store_path) {
        Ok(session) => session,
        Err(err) => {
            cleanup_checkout_host(&mut main_session);
            return Err(err);
        }
    };
    let bridge_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < bridge_deadline {
        main_session.hide_window();
        if store_session
            .eval_string("typeof window.__TAURI_INTERNALS__?.invoke === 'function' ? 'ready' : 'wait'")
            .is_ok_and(|s| s == "ready")
        {
            break;
        }
        thread::sleep(Duration::from_millis(150));
    }

    let ns_json = serde_json::to_string(namespace).map_err(|_| "Invalid offer namespace")?;
    let id_json = serde_json::to_string(offer_id).map_err(|_| "Invalid offer id")?;
    if let Err(err) = store_session.eval_string(&build_checkout_invoke_script(&ns_json, &id_json)) {
        cleanup_checkout_host(&mut main_session);
        return Err(err);
    }

    let deadline = Instant::now() + Duration::from_secs(600);
    let outcome = loop {
        if Instant::now() >= deadline {
            close_stale_checkout_overlay(port);
            break Ok(false);
        }
        if main_session
            .eval_string("window.__raesirCheckoutClosed ? 'closed' : 'open'")
            .is_ok_and(|s| s == "closed")
        {
            close_stale_checkout_overlay(port);
            break Ok(false);
        }
        let state = match store_session.eval_string("window.__raesirCheckoutState || 'pending'") {
            Ok(state) => state,
            Err(_) => break Ok(false),
        };
        if state == "ok" {
            break Ok(true);
        }
        if state == "cancelled" {
            break Ok(false);
        }
        if let Some(err) = state.strip_prefix("err:") {
            break Err(err.to_owned());
        }
        thread::sleep(Duration::from_millis(250));
    };

    if matches!(outcome, Ok(true)) {
        let _ = main_session.eval_string(
            "(() => { try { window.__TAURI_INTERNALS__.invoke('get_library_full_bundle'); } catch (_) {} return 'ok'; })()",
        );
    }
    cleanup_checkout_host(&mut main_session);
    if matches!(outcome, Ok(true)) {
        thread::sleep(Duration::from_millis(700));
    }
    outcome
}

fn cleanup_checkout_host(session: &mut Session) {
    let _ = session.eval_string(
        "(() => { if (typeof window.__raesirCheckoutCleanup === 'function') window.__raesirCheckoutCleanup(); return 'ok'; })()",
    );
    session.hide_window();
}

fn build_checkout_prepare_script() -> String {
    r#"(() => {
        if (typeof window.__raesirCheckoutCleanup === 'function') {
            try { window.__raesirCheckoutCleanup(); } catch (_) {}
        }
        window.__raesirCheckoutPrep = 'pending';
        window.__raesirCheckoutClosed = false;
        const internals = window.__TAURI_INTERNALS__;
        const hide = async () => {
            try { await internals.invoke('plugin:window|hide', { label: 'main' }); } catch (_) {}
        };
        const pushFullHole = async () => {
            const cw = Math.max(1, Math.round(window.innerWidth || 540));
            const ch = Math.max(1, Math.round(window.innerHeight || 740));
            try {
                await internals.invoke('set_layout', {
                    contentHole: { x: 0, y: 0, width: cw, height: ch },
                    socialHole: null,
                    interactive: [],
                    devicePixelRatio: window.devicePixelRatio || 1,
                    cssViewportWidth: cw,
                    cssViewportHeight: ch
                });
            } catch (_) {}
        };
        const clearHole = async () => {
            const cw = Math.max(1, Math.round(window.innerWidth || 540));
            const ch = Math.max(1, Math.round(window.innerHeight || 740));
            try {
                await internals.invoke('set_layout', {
                    contentHole: null,
                    socialHole: null,
                    interactive: [],
                    devicePixelRatio: window.devicePixelRatio || 1,
                    cssViewportWidth: cw,
                    cssViewportHeight: ch
                });
            } catch (_) {}
        };
        const sizeCompact = async () => {
            const w = 540, h = 740;
            const x = Math.max(0, Math.round(((window.screen?.availWidth || 1440) - w) / 2));
            const y = Math.max(0, Math.round(((window.screen?.availHeight || 900) - h) / 2));
            try { await internals.invoke('plugin:window|unmaximize', { label: 'main' }); } catch (_) {}
            try { await internals.invoke('plugin:window|set_size', { label: 'main', value: { Logical: { width: w, height: h } } }); } catch (_) {}
            try { await internals.invoke('plugin:window|set_position', { label: 'main', value: { Logical: { x, y } } }); } catch (_) {}
            try { await internals.invoke('plugin:window|set_title', { label: 'main', value: 'Epic Games Checkout' }); } catch (_) {}
        };
        let unlistenId = null;
        let overlayVisible = false;
        let shownAt = 0;
        const onResize = () => {
            if (overlayVisible) pushFullHole();
        };
        window.addEventListener('resize', onResize);
        const tick = setInterval(() => {
            if (!overlayVisible) {
                hide();
                return;
            }
            pushFullHole();
            if (shownAt > 0 && Date.now() - shownAt > 1500) {
                internals.invoke('plugin:window|is_visible', { label: 'main' })
                    .then((vis) => {
                        if (vis === false && overlayVisible) {
                            window.__raesirCheckoutClosed = true;
                        }
                    })
                    .catch(() => {});
            }
        }, 180);
        const prevVisibility = document.documentElement.style.visibility;
        const prevBg = document.documentElement.style.background;
        window.__raesirCheckoutCleanup = () => {
            overlayVisible = false;
            shownAt = 0;
            clearInterval(tick);
            window.removeEventListener('resize', onResize);
            clearHole();
            hide();
            if (unlistenId !== null) {
                const id = unlistenId;
                unlistenId = null;
                internals.invoke('plugin:event|unlisten', {
                    event: 'checkout-overlay-visibility-event',
                    eventId: id
                }).catch(() => {});
            }
            document.documentElement.style.visibility = prevVisibility;
            document.documentElement.style.background = prevBg;
            internals.invoke('plugin:window|set_title', { label: 'main', value: 'Epic Games Launcher' }).catch(() => {});
            window.__raesirCheckoutCleanup = null;
        };
        (async () => {
            try {
                await hide();
                let auth = null;
                for (let i = 0; i < 20; i++) {
                    auth = await internals.invoke('auth_get_state');
                    if (auth && auth.authenticationStatus === 'authenticated') break;
                    const status = String(auth?.authenticationStatus || '').toLowerCase();
                    if (!auth?.restoreRetrying && status === 'unauthenticated' && i >= 3) break;
                    await new Promise((r) => setTimeout(r, 250));
                }
                if (!auth || auth.authenticationStatus !== 'authenticated') {
                    window.__raesirCheckoutPrep = 'err:Sign in to Epic Games v2 in Settings -> Providers first.';
                    return;
                }
                await sizeCompact();
                document.documentElement.style.visibility = 'hidden';
                document.documentElement.style.background = '#121212';
                const cb = internals.transformCallback((ev) => {
                    const visible = ev && (ev.payload === true || (ev.payload && ev.payload.visible === true));
                    overlayVisible = Boolean(visible);
                    if (overlayVisible) {
                        sizeCompact().then(async () => {
                            if (!overlayVisible) return;
                            await pushFullHole();
                            try { await internals.invoke('plugin:window|show', { label: 'main' }); } catch (_) {}
                            try { await internals.invoke('plugin:window|set_focus', { label: 'main' }); } catch (_) {}
                            await pushFullHole();
                            shownAt = Date.now();
                        });
                    } else {
                        shownAt = 0;
                        clearHole();
                        hide();
                    }
                });
                try {
                    unlistenId = await internals.invoke('plugin:event|listen', {
                        event: 'checkout-overlay-visibility-event',
                        target: { kind: 'Any' },
                        handler: cb
                    });
                } catch (_) {}
                try {
                    await internals.invoke('store_create_webview', {
                        bounds: { x: 0, y: 0, width: 540, height: 740 },
                        revealOnLoad: false
                    });
                } catch (_) {}
                try {
                    await internals.invoke('store_set_bounds', {
                        bounds: { x: 0, y: 0, width: 540, height: 740 }
                    });
                } catch (_) {}
                await hide();
                window.__raesirCheckoutPrep = 'ready';
            } catch (e) {
                const msg = typeof e === 'string' ? e : (e && e.message ? e.message : JSON.stringify(e));
                window.__raesirCheckoutPrep = 'err:Epic Games checkout setup failed: ' + msg;
            }
        })();
        return 'started';
    })()"#
        .to_owned()
}

fn build_checkout_invoke_script(ns_json: &str, id_json: &str) -> String {
    format!(
        r#"(() => {{
            window.__raesirCheckoutState = 'pending';
            const internals = window.__TAURI_INTERNALS__;
            (async () => {{
                try {{
                    const res = await internals.invoke('bridge_request_purchase', {{
                        offers: [{{ offerNamespace: {ns_json}, offerId: {id_json} }}]
                    }});
                    if (res && typeof res === 'object' && res.outcome === 'success') {{
                        window.__raesirCheckoutState = 'ok';
                    }} else {{
                        const reason = (res && typeof res === 'object' && res.value) ? String(res.value) : 'PurchaseFailure';
                        if (reason.toLowerCase().includes('cancel')) {{
                            window.__raesirCheckoutState = 'cancelled';
                        }} else {{
                            window.__raesirCheckoutState = 'err:Epic Games checkout failed: ' + reason;
                        }}
                    }}
                }} catch (e) {{
                    const msg = typeof e === 'string' ? e : (e && e.message ? e.message : JSON.stringify(e));
                    if (String(msg).toLowerCase().includes('cancel')) {{
                        window.__raesirCheckoutState = 'cancelled';
                    }} else {{
                        window.__raesirCheckoutState = 'err:Epic Games checkout failed: ' + msg;
                    }}
                }}
            }})();
            return 'started';
        }})()"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_webkit_inspector_socket_only_for_tauri_origin() {
        let html = r#"<div class="targeturl">tauri://localhost</div><input onclick="window.open('Main.html?ws=' + window.location.host + '/socket/1/1/WebPage', '_blank')">"#;
        assert_eq!(
            extract_websocket_path_for(html, "tauri://localhost").as_deref(),
            Some("/socket/1/1/WebPage")
        );
        let foreign = r#"<div class="targeturl">https://example.com</div><input onclick="/socket/1/1/WebPage">"#;
        assert_eq!(extract_websocket_path_for(foreign, "tauri://localhost"), None);
    }

    #[test]
    fn extracts_store_webview_target_separately_from_main_target() {
        let html = r#"<table><tbody><tr><td class="data"><div class="targeturl">tauri://localhost/library</div></td><td><input onclick="window.open('Main.html?ws=' + window.location.host + '/socket/1/1/WebPage')"></td></tr></tbody><tbody><tr><td class="data"><div class="targeturl">https://store.epicgames.com/?lang=en-US</div></td><td><input onclick="window.open('Main.html?ws=' + window.location.host + '/socket/1/3/WebPage')"></td></tr></tbody></table>"#;
        assert_eq!(
            extract_websocket_path_for(html, "tauri://localhost").as_deref(),
            Some("/socket/1/1/WebPage")
        );
        assert_eq!(
            extract_websocket_path_for(html, "store.epicgames.com").as_deref(),
            Some("/socket/1/3/WebPage")
        );
    }

    #[test]
    fn checkout_scripts_bind_offer_and_overlay_visibility_handlers() {
        let prep = build_checkout_prepare_script();
        assert!(prep.contains("checkout-overlay-visibility-event"));
        assert!(prep.contains("store_create_webview"));
        assert!(prep.contains("set_layout"));
        assert!(prep.contains("contentHole"));
        assert!(prep.contains("plugin:window|is_visible"));
        let ns = serde_json::to_string("fn").unwrap();
        let id = serde_json::to_string("09176f4ff7564bbbb499bbe20bd6348f").unwrap();
        let invoke = build_checkout_invoke_script(&ns, &id);
        assert!(invoke.contains("bridge_request_purchase"));
        assert!(invoke.contains(r#"offerNamespace: "fn""#));
        assert!(invoke.contains(r#"offerId: "09176f4ff7564bbbb499bbe20bd6348f""#));
    }

    #[test]
    fn parses_and_persists_inspector_port() {
        assert_eq!(parse_inspector_port("32931\n"), Some(32931));
        assert_eq!(parse_inspector_port("127.0.0.1:32931"), Some(32931));
        assert_eq!(parse_inspector_port("0"), None);
        assert_eq!(parse_inspector_port("invalid"), None);
        assert_eq!(
            parse_inspector_port_from_environ(
                b"HOME=/tmp\0WEBKIT_INSPECTOR_HTTP_SERVER=127.0.0.1:41234\0DISPLAY=:0\0"
            ),
            Some(41234)
        );
        assert_eq!(parse_inspector_port_from_environ(b"HOME=/tmp\0"), None);

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("epic-v2/inspector.port");
        assert_eq!(read_port_file(&file), None);
        write_port_file(&file, 32931);
        assert_eq!(read_port_file(&file), Some(32931));
    }

    #[test]
    fn parses_launch_outcomes_and_proton_install_progress() {
        assert_eq!(
            parse_launch_result(r#"{"ok":true}"#).unwrap(),
            LaunchOutcome::Launched
        );
        assert_eq!(
            parse_launch_result(
                r#"{"ok":false,"code":"PROTON_RUNTIME_MISSING","message":"Proton runtime missing: GE-Proton11-14"}"#
            )
            .unwrap(),
            LaunchOutcome::ProtonRuntimeMissing("Proton runtime missing: GE-Proton11-14".into())
        );
        assert!(
            parse_launch_result(
                r#"{"ok":false,"code":"EULA_DECLINED","message":"EULA must be accepted"}"#
            )
            .unwrap_err()
            .contains("EULA must be accepted")
        );
        assert_eq!(
            parse_launch_result(
                r#"{"ok":false,"code":"LAUNCH_AUTH_UNAVAILABLE","message":"Not authenticated"}"#
            )
            .unwrap_err(),
            crate::steam_control::Error::EpicV2SignInRequired.message()
        );

        let progress = parse_proton_progress(
            r#"{"version":"GE-Proton11-14","phase":"downloading","downloaded":250,"total":1000}"#,
        )
        .unwrap();
        assert_eq!(progress.version.as_deref(), Some("GE-Proton11-14"));
        assert_eq!(progress.phase, "downloading");
        assert_eq!(progress.downloaded, Some(250));
        assert_eq!(progress.total, Some(1000));
        assert_eq!(parse_proton_progress(r#"{"phase":""}"#), None);
    }
}
