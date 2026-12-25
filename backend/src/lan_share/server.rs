use super::{
    CommandState, ShareTarget, SharedInner, TargetInfo, TransferKind, exec, hostname, list_entries,
    resolve_target_dir, sanitize_filename, sanitize_rel_path,
};
use crate::{downloads::format_bytes, emulation};
use chrono::Utc;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const WEB_UI_HTML: &str = include_str!("ui.html");
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_JSON_BODY: usize = 2 * 1024 * 1024;
const MAX_DIAG_BODY: usize = 4 * 1024 * 1024;
const STREAM_BUF_SIZE: usize = 64 * 1024;

struct RequestHead {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
}

pub(super) fn serve_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    inner: Arc<SharedInner>,
) {
    let _ = listener.set_nonblocking(false);
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let inner = inner.clone();
                let _ = thread::Builder::new()
                    .name("raesir-lan-conn".into())
                    .spawn(move || handle_connection(stream, inner));
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn handle_connection(stream: TcpStream, inner: Arc<SharedInner>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::with_capacity(STREAM_BUF_SIZE, stream);
    let mut writer = writer_stream;

    let head = match read_request_head(&mut reader) {
        Ok(Some(head)) => head,
        Ok(None) => return,
        Err(msg) => {
            let _ = write_json_response(&mut writer, 400, &serde_json::json!({ "error": msg }));
            return;
        }
    };

    if head
        .headers
        .get("expect")
        .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"))
    {
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }

    match (head.method.as_str(), head.path.as_str()) {
        ("OPTIONS", _) => {
            let _ = write_empty(&mut writer, 204);
        }
        ("GET", "/") | ("GET", "/index.html") => {
            let _ = write_bytes(&mut writer, 200, "text/html; charset=utf-8", WEB_UI_HTML.as_bytes());
        }
        ("HEAD", "/") | ("HEAD", "/index.html") => {
            let _ = write_head(&mut writer, 200, "text/html; charset=utf-8", WEB_UI_HTML.len() as u64);
        }
        ("GET", "/api/state") => handle_state(&mut writer, &inner),
        ("GET", "/api/files") => handle_list_files(&mut writer, &head, &inner),
        ("POST", "/api/upload") => handle_upload(&mut reader, &mut writer, &head, &inner),
        ("POST", "/api/mkdir") => handle_mkdir(&mut reader, &mut writer, &head, &inner),
        ("DELETE", "/api/file") => handle_delete_file(&mut writer, &head, &inner),
        ("POST", "/api/snippets") => handle_add_snippet(&mut reader, &mut writer, &head, &inner),
        ("DELETE", path) if path.starts_with("/api/snippets/") => {
            let id = percent_decode(&path["/api/snippets/".len()..]);
            match inner.remove_snippet(&id) {
                Ok(removed) => {
                    let _ = write_json_response(&mut writer, 200, &serde_json::json!({ "removed": removed }));
                }
                Err(err) => {
                    let _ = write_json_response(&mut writer, 500, &serde_json::json!({ "error": err }));
                }
            }
        }
        ("POST", "/api/import") => handle_import(&mut reader, &mut writer, &head, &inner),
        ("POST", "/api/exec") => handle_exec(&mut reader, &mut writer, &head, &inner),
        ("GET", path) if path.starts_with("/api/exec/") => {
            if !verify_pin(&mut writer, &head, &inner) {
                return;
            }
            let id = percent_decode(&path["/api/exec/".len()..]);
            let job = inner
                .jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id);
            match job {
                Some(j) => {
                    let _ = write_json_response(&mut writer, 200, &j);
                }
                None => {
                    let _ = write_json_response(&mut writer, 404, &serde_json::json!({ "error": "Job not found" }));
                }
            }
        }
        ("POST", "/api/ssh/authorize-key") => {
            handle_ssh_authorize_key(&mut reader, &mut writer, &head, &inner);
        }
        ("POST", "/__diag") => handle_diag(&mut reader, &mut writer, &head, &inner),
        ("GET", path) | ("HEAD", path) if path.starts_with("/files/") => {
            handle_download(&mut writer, &head, &inner, head.method == "HEAD");
        }
        _ => {
            let _ = write_json_response(&mut writer, 404, &serde_json::json!({ "error": "Not found" }));
        }
    }
}

fn read_request_head(reader: &mut BufReader<TcpStream>) -> Result<Option<RequestHead>, String> {
    let mut line = String::new();
    let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(None);
    }
    let mut total_bytes = n;
    let mut parts = line.trim_end_matches(['\r', '\n']).split_whitespace();
    let method = parts
        .next()
        .ok_or("Missing HTTP method")?
        .to_ascii_uppercase();
    let raw_target = parts.next().ok_or("Missing HTTP target")?;

    let (raw_path, raw_query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (raw_target, None),
    };
    let path = percent_decode(raw_path);
    let mut query = HashMap::new();
    if let Some(q) = raw_query {
        for pair in q.split('&').filter(|s| !s.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            query.insert(percent_decode_query(k), percent_decode_query(v));
        }
    }

    let mut headers = HashMap::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        total_bytes += read;
        if total_bytes > MAX_HEADER_BYTES {
            return Err("Request headers too large".into());
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), val.trim().to_owned());
        }
    }

    Ok(Some(RequestHead {
        method,
        path,
        query,
        headers,
    }))
}

fn handle_state(writer: &mut TcpStream, inner: &SharedInner) {
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let events = inner
        .events
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let recent_commands = inner
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .recent();
    let targets: Vec<TargetInfo> = ShareTarget::ALL
        .into_iter()
        .map(|t| {
            let path = resolve_target_dir(&cfg, t);
            TargetInfo {
                id: t.id(),
                label: t.label(),
                exists: path.is_dir(),
                path: path.to_string_lossy().into_owned(),
            }
        })
        .collect();
    let ssh = exec::read_ssh_status();
    let payload = serde_json::json!({
        "hostname": hostname(),
        "is_steam_deck": emulation::is_steam_deck(),
        "os": std::env::consts::OS,
        "exec_mode": cfg.exec_mode.id(),
        "exec_mode_label": cfg.exec_mode.label(),
        "exec_mode_desc": cfg.exec_mode.description(),
        "session_only": cfg.session_only,
        "ssh": ssh,
        "targets": targets,
        "snippets": cfg.snippets,
        "events": events,
        "commands": recent_commands,
        "revision": inner.revision.load(Ordering::Relaxed),
    });
    let _ = write_json_response(writer, 200, &payload);
}

fn handle_list_files(writer: &mut TcpStream, head: &RequestHead, inner: &SharedInner) {
    let target_id = head.query.get("target").map(String::as_str).unwrap_or("share");
    let Some(target) = ShareTarget::from_id(target_id) else {
        let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Unknown target" }));
        return;
    };
    let rel_raw = head.query.get("path").map(String::as_str).unwrap_or("");
    let rel = match sanitize_rel_path(rel_raw) {
        Ok(p) => p,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, target);
    match list_entries(&root, &rel) {
        Ok(entries) => {
            let _ = write_json_response(
                writer,
                200,
                &serde_json::json!({
                    "target": target.id(),
                    "root": root.to_string_lossy(),
                    "path": rel.to_string_lossy().replace('\\', "/"),
                    "entries": entries,
                }),
            );
        }
        Err(err) => {
            let _ = write_json_response(writer, 500, &serde_json::json!({ "error": err }));
        }
    }
}

fn handle_download(
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
    head_only: bool,
) {
    let tail = &head.path["/files/".len()..];
    let (target_id, rel_str) = match tail.split_once('/') {
        Some((t, r)) => (t, r),
        None => {
            let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "File not found" }));
            return;
        }
    };
    let Some(target) = ShareTarget::from_id(target_id) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "Unknown target" }));
        return;
    };
    let rel = match sanitize_rel_path(rel_str) {
        Ok(p) if !p.as_os_str().is_empty() => p,
        _ => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Invalid path" }));
            return;
        }
    };
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, target);
    let full = root.join(&rel);
    let Ok(canon_root) = fs::canonicalize(&root) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "Not found" }));
        return;
    };
    let Ok(canon_file) = fs::canonicalize(&full) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "File not found" }));
        return;
    };
    if !canon_file.starts_with(&canon_root) || !canon_file.is_file() {
        let _ = write_json_response(writer, 403, &serde_json::json!({ "error": "Forbidden" }));
        return;
    }

    let Ok(mut file) = File::open(&canon_file) else {
        let _ = write_json_response(writer, 500, &serde_json::json!({ "error": "Could not open file" }));
        return;
    };
    let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mime = guess_mime(&canon_file);
    let filename = canon_file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let force_download = head.query.get("download").is_some_and(|v| v == "1" || v == "true");

    let (status_line, start, length, content_range) =
        if let Some(range) = head.headers.get("range").and_then(|r| parse_range(r, total_len)) {
            let (s, e) = range;
            let len = e.saturating_sub(s) + 1;
            (
                "HTTP/1.1 206 Partial Content",
                s,
                len,
                Some(format!("bytes {s}-{e}/{total_len}")),
            )
        } else {
            ("HTTP/1.1 200 OK", 0, total_len, None)
        };

    let mut resp_head = format!(
        "{status_line}\r\nContent-Type: {mime}\r\nContent-Length: {length}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n"
    );
    if let Some(cr) = content_range {
        resp_head.push_str(&format!("Content-Range: {cr}\r\n"));
    }
    if force_download {
        let ascii_fallback: String = filename
            .chars()
            .map(|c| if c.is_ascii() && c != '"' && c != '\\' { c } else { '_' })
            .collect();
        let encoded = percent_encode(&filename);
        resp_head.push_str(&format!(
            "Content-Disposition: attachment; filename=\"{ascii_fallback}\"; filename*=UTF-8''{encoded}\r\n"
        ));
    }
    resp_head.push_str("\r\n");

    if writer.write_all(resp_head.as_bytes()).is_err() {
        return;
    }
    if head_only {
        let _ = writer.flush();
        return;
    }

    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let _ = writer.set_write_timeout(None);
    let mut remaining = length;
    let mut buf = vec![0u8; STREAM_BUF_SIZE];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        match file.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => {
                if writer.write_all(&buf[..n]).is_err() {
                    return;
                }
                remaining -= n as u64;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
    let _ = writer.flush();
    if start == 0 {
        inner.record_event(
            TransferKind::Download,
            format!("Sent {} ({})", filename, format_bytes(total_len)),
        );
    }
}

fn handle_upload(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
) {
    let target_id = head.query.get("target").map(String::as_str).unwrap_or("share");
    let Some(target) = ShareTarget::from_id(target_id) else {
        let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Unknown target" }));
        return;
    };
    let rel_raw = head.query.get("path").map(String::as_str).unwrap_or("");
    let rel = match sanitize_rel_path(rel_raw) {
        Ok(p) => p,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let content_len: u64 = match head
        .headers
        .get("content-length")
        .and_then(|s| s.parse::<u64>().ok())
    {
        Some(len) => len,
        None => {
            let _ = write_json_response(
                writer,
                411,
                &serde_json::json!({ "error": "Content-Length header is required" }),
            );
            return;
        }
    };

    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, target);
    let dest_dir = if rel.as_os_str().is_empty() {
        root.clone()
    } else {
        root.join(&rel)
    };
    if let Err(err) = fs::create_dir_all(&dest_dir) {
        let _ = write_json_response(
            writer,
            500,
            &serde_json::json!({ "error": format!("Cannot create folder: {err}") }),
        );
        return;
    }

    let content_type = head
        .headers
        .get("content-type")
        .map(String::as_str)
        .unwrap_or("");

    let _ = reader.get_ref().set_read_timeout(None);

    let (saved_name, written_bytes, dest_path) =
        if let Some(boundary) = parse_multipart_boundary(content_type) {
            match stream_multipart_upload(reader, content_len, &boundary, &dest_dir) {
                Ok(res) => res,
                Err(err) => {
                    let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
                    return;
                }
            }
        } else {
            let raw_name = head
                .query
                .get("name")
                .or_else(|| head.headers.get("x-filename"))
                .map(String::as_str)
                .unwrap_or("");
            let filename = match sanitize_filename(raw_name) {
                Ok(n) => n,
                Err(err) => {
                    let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
                    return;
                }
            };
            let dest_path = dest_dir.join(&filename);
            let mut tmp = match tempfile::NamedTempFile::new_in(&dest_dir) {
                Ok(t) => t,
                Err(err) => {
                    let _ = write_json_response(
                        writer,
                        500,
                        &serde_json::json!({ "error": format!("Temp file error: {err}") }),
                    );
                    return;
                }
            };
            let written = match copy_exact(reader, tmp.as_file_mut(), content_len) {
                Ok(n) => n,
                Err(err) => {
                    let _ = write_json_response(
                        writer,
                        400,
                        &serde_json::json!({ "error": format!("Upload interrupted: {err}") }),
                    );
                    return;
                }
            };
            if let Err(err) = tmp.persist(&dest_path) {
                let _ = write_json_response(
                    writer,
                    500,
                    &serde_json::json!({ "error": format!("Could not save file: {err}") }),
                );
                return;
            }
            (filename, written, dest_path)
        };

    inner.record_event(
        TransferKind::Upload,
        format!(
            "Received {} ({}) → {}",
            saved_name,
            format_bytes(written_bytes),
            target.label()
        ),
    );
    let _ = write_json_response(
        writer,
        200,
        &serde_json::json!({
            "ok": true,
            "name": saved_name,
            "size": written_bytes,
            "path": dest_path.to_string_lossy(),
        }),
    );
}

#[derive(Deserialize)]
struct MkdirReq {
    target: String,
    #[serde(default)]
    path: String,
    name: String,
}

fn handle_mkdir(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
) {
    let body = match read_bounded_body(reader, head, MAX_JSON_BODY) {
        Ok(b) => b,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let req: MkdirReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err.to_string() }));
            return;
        }
    };
    let Some(target) = ShareTarget::from_id(&req.target) else {
        let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Unknown target" }));
        return;
    };
    let rel = match sanitize_rel_path(&req.path) {
        Ok(p) => p,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let name = match sanitize_filename(&req.name) {
        Ok(n) => n,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, target);
    let full = if rel.as_os_str().is_empty() {
        root.join(&name)
    } else {
        root.join(&rel).join(&name)
    };
    match fs::create_dir_all(&full) {
        Ok(()) => {
            inner.revision.fetch_add(1, Ordering::Relaxed);
            let _ = write_json_response(writer, 200, &serde_json::json!({ "ok": true }));
        }
        Err(err) => {
            let _ = write_json_response(writer, 500, &serde_json::json!({ "error": err.to_string() }));
        }
    }
}

fn handle_delete_file(writer: &mut TcpStream, head: &RequestHead, inner: &SharedInner) {
    let target_id = head.query.get("target").map(String::as_str).unwrap_or("share");
    let Some(target) = ShareTarget::from_id(target_id) else {
        let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Unknown target" }));
        return;
    };
    let rel_raw = head.query.get("path").map(String::as_str).unwrap_or("");
    let rel = match sanitize_rel_path(rel_raw) {
        Ok(p) if !p.as_os_str().is_empty() => p,
        _ => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Invalid path" }));
            return;
        }
    };
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, target);
    let full = root.join(&rel);
    let Ok(canon_root) = fs::canonicalize(&root) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "Not found" }));
        return;
    };
    let Ok(canon_target) = fs::canonicalize(&full) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "Not found" }));
        return;
    };
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        let _ = write_json_response(writer, 403, &serde_json::json!({ "error": "Forbidden" }));
        return;
    }
    let res = if canon_target.is_dir() {
        fs::remove_dir_all(&canon_target)
    } else {
        fs::remove_file(&canon_target)
    };
    match res {
        Ok(()) => {
            inner.revision.fetch_add(1, Ordering::Relaxed);
            let _ = write_json_response(writer, 200, &serde_json::json!({ "ok": true }));
        }
        Err(err) => {
            let _ = write_json_response(writer, 500, &serde_json::json!({ "error": err.to_string() }));
        }
    }
}

#[derive(Deserialize)]
struct SnippetReq {
    #[serde(default)]
    label: String,
    text: String,
}

fn handle_add_snippet(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
) {
    let body = match read_bounded_body(reader, head, MAX_JSON_BODY) {
        Ok(b) => b,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let req: SnippetReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err.to_string() }));
            return;
        }
    };
    match inner.add_snippet(req.label, req.text) {
        Ok(snippet) => {
            let _ = write_json_response(writer, 200, &snippet);
        }
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
        }
    }
}

#[derive(Deserialize)]
struct ImportReq {
    target: String,
    path: String,
}

fn handle_import(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
) {
    let body = match read_bounded_body(reader, head, MAX_JSON_BODY) {
        Ok(b) => b,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let req: ImportReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err.to_string() }));
            return;
        }
    };
    let Some(target) = ShareTarget::from_id(&req.target) else {
        let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Unknown target" }));
        return;
    };
    let rel = match sanitize_rel_path(&req.path) {
        Ok(p) if !p.as_os_str().is_empty() => p,
        _ => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Invalid path" }));
            return;
        }
    };
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, target);
    let full = root.join(&rel);
    let Ok(canon_root) = fs::canonicalize(&root) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "Not found" }));
        return;
    };
    let Ok(canon_file) = fs::canonicalize(&full) else {
        let _ = write_json_response(writer, 404, &serde_json::json!({ "error": "File not found" }));
        return;
    };
    if !canon_file.starts_with(&canon_root) {
        let _ = write_json_response(writer, 403, &serde_json::json!({ "error": "Forbidden" }));
        return;
    }

    let name = canon_file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = canon_file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let result = if ext == "keys" || name.eq_ignore_ascii_case("prod.keys") || name.eq_ignore_ascii_case("title.keys") {
        emulation::install_switch_keys(&[canon_file]).map(|rep| {
            format!(
                "Installed {} to {} emulator(s)",
                rep.files_installed.join(", "),
                rep.target_dirs.len()
            )
        })
    } else if matches!(ext.as_str(), "nsp" | "xci" | "nca" | "nro") {
        emulation::import_games(&inner.data_dir, "eden", &[canon_file]).map(|rep| {
            inner.library_dirty.store(true, Ordering::Release);
            format!("Imported {} Switch title(s) into Raesir", rep.roms_added.max(1))
        })
    } else if matches!(ext.as_str(), "wua" | "rpx" | "wud" | "wux") {
        emulation::import_games(&inner.data_dir, "cemu", &[canon_file]).map(|rep| {
            inner.library_dirty.store(true, Ordering::Release);
            format!("Imported {} Wii U title(s) into Raesir", rep.roms_added.max(1))
        })
    } else {
        Err("Unsupported file type for direct import".into())
    };

    match result {
        Ok(message) => {
            inner.record_event(TransferKind::Import, message.clone());
            let _ = write_json_response(writer, 200, &serde_json::json!({ "ok": true, "message": message }));
        }
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
        }
    }
}

fn verify_pin(writer: &mut TcpStream, head: &RequestHead, inner: &SharedInner) -> bool {
    if let (Some(origin), Some(host)) = (head.headers.get("origin"), head.headers.get("host")) {
        let allowed_http = format!("http://{host}");
        let allowed_https = format!("https://{host}");
        if origin != &allowed_http && origin != &allowed_https {
            let _ = write_json_response(
                writer,
                403,
                &serde_json::json!({ "error": "Cross-origin requests are rejected" }),
            );
            return false;
        }
    }
    let expected = inner
        .session_pin
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let provided = head
        .headers
        .get("x-raesir-pin")
        .map(String::as_str)
        .unwrap_or("");
    if provided.trim() != expected {
        let _ = write_json_response(
            writer,
            401,
            &serde_json::json!({ "error": "Invalid session PIN — check the 6-digit PIN in Raesir LAN Share" }),
        );
        return false;
    }
    true
}

#[derive(Deserialize)]
struct ExecReq {
    command: String,
    #[serde(default)]
    as_root: bool,
    #[serde(default)]
    sudo_password: Option<String>,
}

fn handle_exec(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &Arc<SharedInner>,
) {
    if !verify_pin(writer, head, inner) {
        return;
    }
    let body = match read_bounded_body(reader, head, MAX_JSON_BODY) {
        Ok(b) => b,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let req: ExecReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err.to_string() }));
            return;
        }
    };
    let command = req.command.trim().to_owned();
    if command.is_empty() {
        let _ = write_json_response(writer, 400, &serde_json::json!({ "error": "Command cannot be empty" }));
        return;
    }
    let effective_root = req.as_root || exec::detect_root_intent(&command);
    let (mode, cwd) = {
        let cfg = inner.config.lock().unwrap_or_else(|e| e.into_inner());
        (cfg.exec_mode, resolve_target_dir(&cfg, ShareTarget::Share))
    };

    match exec::should_auto_run(mode, effective_root) {
        Err(reason) => {
            let job = exec::new_job(
                command.clone(),
                effective_root,
                CommandState::Blocked,
                Some(reason.to_owned()),
            );
            inner
                .jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(job.clone(), None);
            inner.record_event(TransferKind::Command, format!("Blocked root: {command}"));
            let _ = write_json_response(writer, 403, &job);
        }
        Ok(false) => {
            let job = exec::new_job(
                command.clone(),
                effective_root,
                CommandState::PendingApproval,
                None,
            );
            inner
                .jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(job.clone(), req.sudo_password);
            inner.record_event(
                TransferKind::Command,
                format!(
                    "Approval needed {}{}",
                    if effective_root { "[ROOT] " } else { "" },
                    command
                ),
            );
            let _ = write_json_response(writer, 202, &job);
        }
        Ok(true) => {
            let job = exec::new_job(command.clone(), effective_root, CommandState::Running, None);
            inner
                .jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(job.clone(), None);
            inner.record_event(
                TransferKind::Command,
                format!(
                    "Running {}{}",
                    if effective_root { "[ROOT] " } else { "" },
                    command
                ),
            );
            let inner_bg = inner.clone();
            let job_bg = job.clone();
            let pw = req.sudo_password;
            let _ = thread::Builder::new()
                .name("raesir-lan-exec".into())
                .spawn(move || {
                    exec::run_job_sync(&inner_bg.jobs, job_bg, pw, &cwd);
                    inner_bg.revision.fetch_add(1, Ordering::Relaxed);
                });
            let _ = write_json_response(writer, 202, &job);
        }
    }
}

#[derive(Deserialize)]
struct SshKeyReq {
    public_key: String,
}

fn handle_ssh_authorize_key(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
) {
    if !verify_pin(writer, head, inner) {
        return;
    }
    let body = match read_bounded_body(reader, head, MAX_JSON_BODY) {
        Ok(b) => b,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
            return;
        }
    };
    let req: SshKeyReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err.to_string() }));
            return;
        }
    };
    match exec::authorize_ssh_key(&req.public_key) {
        Ok((added, total)) => {
            let msg = if added {
                format!("SSH key authorized ({total} total)")
            } else {
                format!("SSH key already authorized ({total} total)")
            };
            inner.record_event(TransferKind::Ssh, msg.clone());
            let _ = write_json_response(
                writer,
                200,
                &serde_json::json!({
                    "ok": true,
                    "added": added,
                    "authorized_keys": total,
                    "message": msg,
                    "ssh": exec::read_ssh_status(),
                }),
            );
        }
        Err(err) => {
            let _ = write_json_response(writer, 400, &serde_json::json!({ "error": err }));
        }
    }
}

fn handle_diag(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &RequestHead,
    inner: &SharedInner,
) {
    let body = match read_bounded_body(reader, head, MAX_DIAG_BODY) {
        Ok(b) => b,
        Err(err) => {
            let _ = write_bytes(writer, 400, "text/plain; charset=utf-8", err.as_bytes());
            return;
        }
    };
    let cfg = inner
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let root = resolve_target_dir(&cfg, ShareTarget::Share);
    let _ = fs::create_dir_all(&root);
    let filename = format!("diag-{}.txt", Utc::now().format("%Y%m%d-%H%M%S"));
    let dest = root.join(&filename);
    if let Err(err) = fs::write(&dest, &body) {
        let msg = format!("Failed to save diagnostic: {err}\n");
        let _ = write_bytes(writer, 500, "text/plain; charset=utf-8", msg.as_bytes());
        return;
    }
    inner.record_event(
        TransferKind::Diag,
        format!("Diagnostic {} ({})", filename, format_bytes(body.len() as u64)),
    );
    let _ = write_bytes(writer, 200, "text/plain; charset=utf-8", b"DIAG RECEIVED OK\n");
}

fn read_bounded_body(
    reader: &mut BufReader<TcpStream>,
    head: &RequestHead,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let len = head
        .headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .ok_or("Missing Content-Length")?;
    if len > max_bytes {
        return Err(format!("Body exceeds {} bytes", max_bytes));
    }
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("Failed reading body: {e}"))?;
    Ok(buf)
}

fn copy_exact<R: Read, W: Write>(reader: &mut R, writer: &mut W, total: u64) -> io::Result<u64> {
    let mut remaining = total;
    let mut buf = vec![0u8; STREAM_BUF_SIZE];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated upload"));
        }
        writer.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    writer.flush()?;
    Ok(total)
}

fn parse_multipart_boundary(content_type: &str) -> Option<String> {
    if !content_type
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        return None;
    }
    for part in content_type.split(';').skip(1) {
        let trimmed = part.trim();
        if let Some(val) = trimmed
            .strip_prefix("boundary=")
            .or_else(|| trimmed.strip_prefix("BOUNDARY="))
        {
            let clean = val.trim_matches('"').trim();
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

fn stream_multipart_upload(
    reader: &mut BufReader<TcpStream>,
    content_len: u64,
    boundary: &str,
    dest_dir: &Path,
) -> Result<(String, u64, PathBuf), String> {
    let mut limited = reader.take(content_len);
    let mut part_reader = BufReader::with_capacity(STREAM_BUF_SIZE, &mut limited);
    let delimiter = format!("--{boundary}");
    let mut line = String::new();
    loop {
        line.clear();
        let n = part_reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Missing multipart boundary".into());
        }
        if line.trim_end_matches(['\r', '\n']) == delimiter {
            break;
        }
    }

    let mut filename: Option<String> = None;
    loop {
        line.clear();
        let n = part_reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Incomplete multipart headers".into());
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if trimmed.to_ascii_lowercase().starts_with("content-disposition:") {
            for seg in trimmed.split(';') {
                let seg = seg.trim();
                if let Some(val) = seg.strip_prefix("filename=") {
                    let clean = val.trim_matches('"');
                    let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
                    if !base.is_empty() {
                        filename = Some(sanitize_filename(base)?);
                    }
                }
            }
        }
    }

    let filename = filename.ok_or("No file field in multipart upload")?;
    let dest_path = dest_dir.join(&filename);
    let mut tmp = tempfile::NamedTempFile::new_in(dest_dir).map_err(|e| e.to_string())?;

    let marker = format!("\r\n--{boundary}").into_bytes();
    let mut carry = Vec::<u8>::new();
    let mut chunk = vec![0u8; STREAM_BUF_SIZE];
    let mut total_written = 0u64;
    let mut finished = false;

    while !finished {
        let n = part_reader.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subslice(&carry, &marker) {
            tmp.write_all(&carry[..pos]).map_err(|e| e.to_string())?;
            total_written += pos as u64;
            finished = true;
        } else if carry.len() > marker.len() {
            let flush_len = carry.len() - marker.len();
            tmp.write_all(&carry[..flush_len]).map_err(|e| e.to_string())?;
            total_written += flush_len as u64;
            carry.drain(..flush_len);
        }
    }
    if !finished && !carry.is_empty() {
        tmp.write_all(&carry).map_err(|e| e.to_string())?;
        total_written += carry.len() as u64;
    }
    tmp.as_file_mut().flush().map_err(|e| e.to_string())?;
    tmp.persist(&dest_path).map_err(|e| e.to_string())?;
    Ok((filename, total_written, dest_path))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= total {
        return None;
    }
    let end = if end_s.is_empty() {
        total - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total - 1)
    };
    (start <= end).then_some((start, end))
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "txt" | "log" | "md" | "ini" | "cfg" | "toml" | "sh" | "py" | "rs" => {
            "text/plain; charset=utf-8"
        }
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

fn write_json_response<T: serde::Serialize>(
    writer: &mut TcpStream,
    status: u16,
    value: &T,
) -> io::Result<()> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    write_bytes(writer, status, "application/json; charset=utf-8", &body)
}

fn write_bytes(
    writer: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    write_head(writer, status, content_type, body.len() as u64)?;
    writer.write_all(body)?;
    writer.flush()
}

fn write_head(
    writer: &mut TcpStream,
    status: u16,
    content_type: &str,
    len: u64,
) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        411 => "Length Required",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    );
    writer.write_all(head.as_bytes())?;
    writer.flush()
}

fn write_empty(writer: &mut TcpStream, status: u16) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} No Content\r\nAccess-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-Filename, X-Raesir-Pin\r\nConnection: close\r\n\r\n"
    );
    writer.write_all(head.as_bytes())?;
    writer.flush()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_decode_query(input: &str) -> String {
    percent_decode(&input.replace('+', " "))
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
