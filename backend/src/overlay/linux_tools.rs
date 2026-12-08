use crate::replay::library::{
    CaptureKind, GameCapture, game_capture_dir, register_capture, unique_capture_path, unix_now,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

pub const FPS_LIMIT_PRESETS: [u32; 9] = [0, 30, 40, 60, 90, 120, 144, 165, 240];

const MANGOHUD_MARKER_START: &str = "# raesir-overlay-begin";
const MANGOHUD_MARKER_END: &str = "# raesir-overlay-end";

static MANGOHUD_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MangoHudOverride {
    pub hidden: bool,
    pub fps_limit: Option<u32>,
}

pub fn apply_mangohud_block(existing: &str, state: Option<&MangoHudOverride>) -> String {
    let mut cleaned = Vec::new();
    let mut skipping = false;
    for line in existing.lines() {
        if line.trim() == MANGOHUD_MARKER_START {
            skipping = true;
            continue;
        }
        if skipping {
            if line.trim() == MANGOHUD_MARKER_END {
                skipping = false;
            }
            continue;
        }
        cleaned.push(line);
    }
    while cleaned.last().is_some_and(|l| l.trim().is_empty()) {
        cleaned.pop();
    }
    let mut out = cleaned.join("\n");
    if let Some(state) = state
        && (state.hidden || state.fps_limit.is_some())
    {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(MANGOHUD_MARKER_START);
        out.push('\n');
        if state.hidden {
            out.push_str("no_display=1\n");
        }
        if let Some(limit) = state.fps_limit {
            out.push_str(&format!("fps_limit={limit}\n"));
        }
        out.push_str(MANGOHUD_MARKER_END);
        out.push('\n');
    } else if !out.is_empty() {
        out.push('\n');
    }
    out
}

pub fn mangohud_config_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("MANGOHUD_CONFIGFILE") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config_home.join("MangoHud").join("MangoHud.conf"))
}

pub fn set_mangohud_override(state: Option<&MangoHudOverride>) -> Result<PathBuf, String> {
    let _guard = MANGOHUD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = mangohud_config_path().ok_or("Could not resolve MangoHud config path")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let updated = apply_mangohud_block(&existing, state);
    fs::write(&path, updated).map_err(|e| format!("Could not update MangoHud.conf: {e}"))?;
    Ok(path)
}

pub fn restore_mangohud_config() {
    let _ = set_mangohud_override(None);
}

#[cfg(target_os = "linux")]
pub fn set_live_fps_limit(game_pids: &[u32], limit: u32, mangohud_hidden: bool) -> Result<String, String> {
    if let Some((display, xauth)) = find_gamescope_display(game_pids)
        && in_path("xprop").is_some()
    {
        let mut cmd = Command::new("xprop");
        cmd.args([
            "-root",
            "-f",
            "GAMESCOPE_FPS_LIMIT",
            "32c",
            "-set",
            "GAMESCOPE_FPS_LIMIT",
            &limit.to_string(),
        ])
        .env("DISPLAY", &display)
        .stdin(Stdio::null());
        match xauth {
            Some(auth) => {
                cmd.env("XAUTHORITY", auth);
            }
            None => {
                cmd.env_remove("XAUTHORITY");
            }
        }
        let out = cmd.output().map_err(|e| format!("xprop failed: {e}"))?;
        if out.status.success() {
            return Ok(if limit == 0 {
                "Gamescope FPS cap removed".into()
            } else {
                format!("Gamescope FPS cap set to {limit}")
            });
        }
    }

    let ov = MangoHudOverride {
        hidden: mangohud_hidden,
        fps_limit: (limit > 0).then_some(limit),
    };
    set_mangohud_override(Some(&ov))?;
    Ok(if limit == 0 {
        "MangoHud FPS cap removed".into()
    } else {
        format!("MangoHud FPS cap set to {limit}")
    })
}

#[cfg(not(target_os = "linux"))]
pub fn set_live_fps_limit(_game_pids: &[u32], _limit: u32, _mangohud_hidden: bool) -> Result<String, String> {
    Err("Live FPS limiter is available on Linux (Gamescope / MangoHud)".into())
}

#[cfg(target_os = "linux")]
fn find_gamescope_display(game_pids: &[u32]) -> Option<(String, Option<String>)> {
    for &pid in game_pids {
        let Ok(bytes) = fs::read(format!("/proc/{pid}/environ")) else {
            continue;
        };
        let mut has_gamescope = false;
        let mut display = None;
        let mut xauth = None;
        for entry in bytes.split(|&b| b == 0) {
            let Ok(text) = std::str::from_utf8(entry) else {
                continue;
            };
            if text.starts_with("GAMESCOPE_WAYLAND_DISPLAY=") {
                has_gamescope = true;
            } else if let Some(v) = text.strip_prefix("DISPLAY=") {
                display = Some(v.to_owned());
            } else if let Some(v) = text.strip_prefix("XAUTHORITY=") {
                xauth = Some(v.to_owned());
            }
        }
        if has_gamescope
            && let Some(display) = display
        {
            return Some((display, xauth));
        }
    }
    None
}

pub fn take_screenshot(
    data_dir: &Path,
    save_root: &Path,
    game_key: &str,
    game_title: &str,
) -> Result<GameCapture, String> {
    let dest_dir = game_capture_dir(save_root, game_title, CaptureKind::Screenshot);
    fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    let dest = unique_capture_path(&dest_dir, "Screenshot", "png");
    capture_screen_to(&dest)?;
    let capture = GameCapture {
        id: uuid::Uuid::new_v4().to_string(),
        game_key: game_key.to_owned(),
        game_title: game_title.to_owned(),
        kind: CaptureKind::Screenshot,
        path: dest,
        thumbnail: None,
        created_at: unix_now(),
        duration_secs: None,
        codec: None,
        lossless: true,
    };
    register_capture(data_dir, capture.clone())?;
    Ok(capture)
}

fn capture_screen_to(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && in_path("grim").is_some() {
            let out = Command::new("grim")
                .arg(path)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("grim failed: {e}"))?;
            if out.status.success() && path.is_file() {
                return Ok(());
            }
        }
        if in_path("spectacle").is_some() {
            let out = Command::new("spectacle")
                .args(["-b", "-n", "-f", "-o"])
                .arg(path)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("spectacle failed: {e}"))?;
            if out.status.success() && path.is_file() {
                return Ok(());
            }
        }
        if in_path("gnome-screenshot").is_some() {
            let out = Command::new("gnome-screenshot")
                .arg("-f")
                .arg(path)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("gnome-screenshot failed: {e}"))?;
            if out.status.success() && path.is_file() {
                return Ok(());
            }
        }
        if in_path("scrot").is_some() {
            let out = Command::new("scrot")
                .arg(path)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("scrot failed: {e}"))?;
            if out.status.success() && path.is_file() {
                return Ok(());
            }
        }
        Err("No screenshot tool found (install grim on Wayland or scrot/spectacle)".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        Err("Screen capture tool is not configured on this platform".into())
    }
}

#[cfg(target_os = "linux")]
fn in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mangohud_block_is_idempotent_and_restores_cleanly() {
        let base = "fps=1\ngpu_stats=1\n";
        let hidden = apply_mangohud_block(
            base,
            Some(&MangoHudOverride {
                hidden: true,
                fps_limit: Some(60),
            }),
        );
        assert!(hidden.contains("no_display=1"));
        assert!(hidden.contains("fps_limit=60"));
        assert!(hidden.contains("fps=1"));

        let updated = apply_mangohud_block(
            &hidden,
            Some(&MangoHudOverride {
                hidden: false,
                fps_limit: Some(120),
            }),
        );
        assert!(!updated.contains("no_display=1"));
        assert!(updated.contains("fps_limit=120"));
        assert_eq!(updated.matches(MANGOHUD_MARKER_START).count(), 1);

        let restored = apply_mangohud_block(&updated, None);
        assert_eq!(restored, base);
    }
}
