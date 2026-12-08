use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const SAVE_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(unix)]
const CONNECT_FOR: Duration = Duration::from_secs(5);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn encode_request(id: u64, name: &str, data: Value) -> String {
    let mut body = json!({ "id": id, "name": name });
    if !data.is_null() {
        body["data"] = data;
    }
    format!("{body}\n")
}

pub fn parse_reply(line: &str, id: u64) -> Option<Result<Value, String>> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let reply_id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
    if reply_id != id && reply_id != 0 {
        return None;
    }
    let data = value.get("data").cloned().unwrap_or(Value::Null);
    Some(match value.get("result").and_then(Value::as_str) {
        Some("ok") => Ok(data),
        _ => Err(data
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| line.trim().to_owned())),
    })
}

#[cfg(unix)]
pub fn save_replay(socket: &Path, seconds: u32) -> Result<PathBuf, String> {
    let reply = request(
        socket,
        "save-replay",
        json!({ "seconds": seconds.max(1) }),
        SAVE_TIMEOUT,
    )?;
    reply
        .as_str()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "The recorder did not report a saved clip path".into())
}

#[cfg(not(unix))]
pub fn save_replay(_socket: &Path, _seconds: u32) -> Result<PathBuf, String> {
    Err("gpu-screen-recorder IPC requires Unix domain sockets".into())
}

#[cfg(unix)]
fn request(socket: &Path, name: &str, data: Value, timeout: Duration) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = connect(socket)?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let payload = encode_request(id, name, data);
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| format!("Could not send {name}: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|e| format!("Timed out waiting for {name}: {e}"))?;
        if read == 0 {
            return Err(format!("Recorder closed IPC socket during {name}"));
        }
        if let Some(answer) = parse_reply(&line, id) {
            return answer;
        }
    }
}

#[cfg(unix)]
fn connect(socket: &Path) -> Result<std::os::unix::net::UnixStream, String> {
    use std::os::unix::net::UnixStream;
    use std::time::Instant;
    let deadline = Instant::now() + CONNECT_FOR;
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(e)
                if Instant::now() < deadline
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => {
                return Err(format!(
                    "Recorder IPC socket unavailable ({}): {e}",
                    socket.display()
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_replies_by_request_id_and_handles_protocol_errors() {
        assert_eq!(
            parse_reply(r#"{"id":7,"result":"ok","data":"/clips/a.mp4"}"#, 7),
            Some(Ok(json!("/clips/a.mp4")))
        );
        assert_eq!(parse_reply(r#"{"id":8,"result":"ok"}"#, 7), None);
        assert_eq!(
            parse_reply(r#"{"id":0,"result":"error","data":"bad id"}"#, 7),
            Some(Err("bad id".into()))
        );
        assert_eq!(parse_reply("garbage", 7), None);
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_save_replay_round_trips_path_and_errors() {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixListener;

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("gsr.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 256];
            let n = conn.read(&mut buf).unwrap();
            let req: Value = serde_json::from_slice(&buf[..n]).unwrap();
            assert_eq!(req["name"], "save-replay");
            assert_eq!(req["data"]["seconds"], 45);
            let id = req["id"].as_u64().unwrap();
            let _ = conn.write_all(
                format!("{{\"id\":{id},\"result\":\"ok\",\"data\":\"/tmp/Replay.mp4\"}}\n")
                    .as_bytes(),
            );
        });
        assert_eq!(
            save_replay(&socket, 45).unwrap(),
            PathBuf::from("/tmp/Replay.mp4")
        );
        server.join().unwrap();

        let err_socket = dir.path().join("gsr-err.sock");
        let listener = UnixListener::bind(&err_socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 256];
            let n = conn.read(&mut buf).unwrap();
            let id = serde_json::from_slice::<Value>(&buf[..n]).unwrap()["id"]
                .as_u64()
                .unwrap();
            let _ = conn.write_all(
                format!("{{\"id\":{id},\"result\":\"error\",\"data\":\"buffer empty\"}}\n")
                    .as_bytes(),
            );
        });
        assert_eq!(save_replay(&err_socket, 30), Err("buffer empty".into()));
        server.join().unwrap();
    }
}
