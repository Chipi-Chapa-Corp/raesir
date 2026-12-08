use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn ffmpeg_available() -> bool {
    in_path("ffmpeg").is_some() && in_path("ffprobe").is_some()
}

pub fn compute_trim_keep(total_duration_secs: f64, overlay_open_secs: f64) -> Option<f64> {
    if !total_duration_secs.is_finite()
        || !overlay_open_secs.is_finite()
        || overlay_open_secs < 0.25
    {
        return None;
    }
    let keep = total_duration_secs - overlay_open_secs;
    (keep >= 1.0).then_some(keep)
}

pub fn trim_end_in_background(path: PathBuf, overlay_open_secs: f64) {
    if overlay_open_secs < 0.25 || !ffmpeg_available() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("raesir-replay-trim".into())
        .spawn(move || {
            lower_thread_priority();
            let _ = trim_end(&path, overlay_open_secs);
        });
}

pub fn trim_end(path: &Path, overlay_open_secs: f64) -> Result<(), String> {
    let duration = probe_duration(path)?;
    let Some(keep) = compute_trim_keep(duration, overlay_open_secs) else {
        return Ok(());
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid replay filename")?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let tmp = path.with_file_name(format!(".{name}.trim.{ext}"));
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-i"])
        .arg(path)
        .args(["-t", &format!("{keep:.3}"), "-map", "0", "-c", "copy"]);
    if ext.eq_ignore_ascii_case("mp4") {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(&tmp)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    let out = cmd.output().map_err(|e| format!("ffmpeg failed: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    if let Some(time) = modified {
        let _ = std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(time));
    }
    Ok(())
}

pub fn generate_thumbnail(video_path: &Path, thumb_path: &Path) -> Result<PathBuf, String> {
    if in_path("ffmpeg").is_none() {
        return Err("ffmpeg is not installed".into());
    }
    if let Some(parent) = thumb_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-sseof", "-1", "-i"])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=640:-2:force_original_aspect_ratio=decrease",
            "-q:v",
            "4",
        ])
        .arg(thumb_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|e| format!("ffmpeg thumbnail failed: {e}"))?;
    if !out.status.success() || !thumb_path.is_file() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(thumb_path.to_path_buf())
}

pub fn probe_duration(path: &Path) -> Result<f64, String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .map_err(|_| "Could not parse clip duration".into())
}

fn in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn lower_thread_priority() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::nice(15);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_trim_duration_and_skips_negligible_or_too_short_clips() {
        assert_eq!(compute_trim_keep(35.0, 4.5), Some(30.5));
        assert_eq!(compute_trim_keep(30.0, 0.1), None);
        assert_eq!(compute_trim_keep(3.0, 2.5), None);
        assert_eq!(compute_trim_keep(f64::NAN, 2.0), None);
        assert_eq!(compute_trim_keep(30.0, -1.0), None);
    }
}
