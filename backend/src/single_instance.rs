use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceMessage {
    #[serde(default)]
    pub show: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardResult {
    Delivered,
    NoInstance,
    Unresponsive(String),
}

pub struct InstanceGuard {
    path: PathBuf,
    stop: Arc<AtomicBool>,
}

impl InstanceGuard {
    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = fs::remove_file(&self.path);
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&self.path);
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.close();
    }
}

fn data_digest(data_dir: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data_dir.to_string_lossy().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn endpoint_path_in(runtime_dir: &Path, data_dir: &Path) -> PathBuf {
    let ext = if cfg!(unix) { "sock" } else { "instance" };
    runtime_dir.join(format!("raesir-{}.{ext}", data_digest(data_dir)))
}

pub fn endpoint_path(data_dir: &Path) -> PathBuf {
    let dir = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| env::temp_dir().join("raesir-runtime"));
    let _ = fs::create_dir_all(&dir);
    endpoint_path_in(&dir, data_dir)
}

#[cfg(unix)]
pub fn try_forward(path: &Path, message: &InstanceMessage) -> io::Result<ForwardResult> {
    use std::os::unix::net::UnixStream;

    let mut stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(ForwardResult::NoInstance),
        Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => {
            let _ = fs::remove_file(path);
            return Ok(ForwardResult::NoInstance);
        }
        Err(err) => return Err(err),
    };
    exchange_message(&mut stream, message)
}

#[cfg(windows)]
pub fn try_forward(path: &Path, message: &InstanceMessage) -> io::Result<ForwardResult> {
    use std::net::{SocketAddr, TcpStream};

    let Ok(info) = fs::read_to_string(path) else {
        return Ok(ForwardResult::NoInstance);
    };
    let Some((port_str, token)) = info.trim().split_once(' ') else {
        let _ = fs::remove_file(path);
        return Ok(ForwardResult::NoInstance);
    };
    let Ok(port) = port_str.parse::<u16>() else {
        let _ = fs::remove_file(path);
        return Ok(ForwardResult::NoInstance);
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
        Ok(stream) => stream,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
            ) =>
        {
            let _ = fs::remove_file(path);
            return Ok(ForwardResult::NoInstance);
        }
        Err(err) => return Err(err),
    };
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let payload = serde_json::json!({ "token": token, "message": message });
    if let Err(err) = stream
        .write_all(payload.to_string().as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
    {
        return Ok(ForwardResult::Unresponsive(err.to_string()));
    }
    let mut ack = String::new();
    match BufReader::new(&stream).read_line(&mut ack) {
        Ok(0) => Ok(ForwardResult::Unresponsive(
            "Existing instance closed connection".into(),
        )),
        Ok(_) if ack.trim() == "ok" => Ok(ForwardResult::Delivered),
        Ok(_) => Ok(ForwardResult::Unresponsive(format!(
            "Unexpected reply: {}",
            ack.trim()
        ))),
        Err(err) => Ok(ForwardResult::Unresponsive(err.to_string())),
    }
}

#[cfg(unix)]
fn exchange_message(
    stream: &mut std::os::unix::net::UnixStream,
    message: &InstanceMessage,
) -> io::Result<ForwardResult> {
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let line = serde_json::to_string(message).map_err(io::Error::other)?;
    if let Err(err) = stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
    {
        return Ok(ForwardResult::Unresponsive(err.to_string()));
    }
    let mut ack = String::new();
    match BufReader::new(&*stream).read_line(&mut ack) {
        Ok(0) => Ok(ForwardResult::Unresponsive(
            "Existing instance closed connection".into(),
        )),
        Ok(_) if ack.trim() == "ok" => Ok(ForwardResult::Delivered),
        Ok(_) => Ok(ForwardResult::Unresponsive(format!(
            "Unexpected reply: {}",
            ack.trim()
        ))),
        Err(err) => Ok(ForwardResult::Unresponsive(err.to_string())),
    }
}

#[cfg(unix)]
pub fn listen(
    path: PathBuf,
    on_message: impl Fn(InstanceMessage) + Send + 'static,
) -> io::Result<InstanceGuard> {
    use std::os::unix::net::UnixListener;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let worker_path = path.clone();
    std::thread::Builder::new()
        .name("raesir-instance".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if worker_stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = incoming else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_ok()
                    && let Ok(msg) = serde_json::from_str::<InstanceMessage>(&line)
                {
                    on_message(msg);
                    let _ = stream.write_all(b"ok\n");
                }
            }
            let _ = fs::remove_file(&worker_path);
        })?;
    Ok(InstanceGuard { path, stop })
}

#[cfg(windows)]
pub fn listen(
    path: PathBuf,
    on_message: impl Fn(InstanceMessage) + Send + 'static,
) -> io::Result<InstanceGuard> {
    use std::net::TcpListener;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = uuid::Uuid::new_v4().to_string();
    fs::write(&path, format!("{port} {token}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let worker_path = path.clone();
    std::thread::Builder::new()
        .name("raesir-instance".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if worker_stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = incoming else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_ok()
                    && let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                    && value.get("token").and_then(|v| v.as_str()) == Some(token.as_str())
                    && let Some(msg_val) = value.get("message")
                    && let Ok(msg) = serde_json::from_value::<InstanceMessage>(msg_val.clone())
                {
                    on_message(msg);
                    let _ = stream.write_all(b"ok\n");
                }
            }
            let _ = fs::remove_file(&worker_path);
        })?;
    Ok(InstanceGuard { path, stop })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn forwards_messages_to_running_instance_and_recovers_from_stale_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let endpoint = endpoint_path_in(dir.path(), &data);

        assert_eq!(
            try_forward(&endpoint, &InstanceMessage::default()).unwrap(),
            ForwardResult::NoInstance
        );

        let (tx, rx) = mpsc::channel();
        let guard = listen(endpoint.clone(), move |msg| {
            let _ = tx.send(msg);
        })
        .unwrap();

        let msg = InstanceMessage {
            show: false,
            launch_key: Some("steam:400".into()),
        };
        assert_eq!(
            try_forward(&endpoint, &msg).unwrap(),
            ForwardResult::Delivered
        );
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), msg);

        drop(guard);
        assert_eq!(
            try_forward(&endpoint, &InstanceMessage { show: true, launch_key: None }).unwrap(),
            ForwardResult::NoInstance
        );
    }
}
