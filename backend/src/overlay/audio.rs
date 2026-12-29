use serde_json::Value;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAudio {
    pub name: String,
    pub binary: String,
    pub volume: u16,
    pub muted: bool,
    pub streams: Vec<u32>,
    pub is_game: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioState {
    pub volume: u16,
    pub muted: bool,
    pub mic_muted: Option<bool>,
    pub apps: Vec<AppAudio>,
}

#[derive(Clone, Debug)]
struct SinkEntry {
    name: String,
    volume: u16,
    muted: bool,
}

#[derive(Clone, Debug)]
struct SinkInputEntry {
    index: u32,
    name: String,
    binary: String,
    pid: Option<u32>,
    volume: u16,
    muted: bool,
    corked: bool,
    role: String,
}

pub fn read(game_pids: &[u32]) -> Option<AudioState> {
    #[cfg(target_os = "linux")]
    {
        linux::read(game_pids)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = game_pids;
        None
    }
}

pub fn game_audio_names(game_pids: &[u32]) -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        linux::game_audio_names(game_pids)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = game_pids;
        Vec::new()
    }
}

pub fn set_master_volume(percent: u16) {
    #[cfg(target_os = "linux")]
    linux::set_master_volume(percent.min(150));
    #[cfg(not(target_os = "linux"))]
    let _ = percent;
}

pub fn step_master_volume(delta: i8) {
    #[cfg(target_os = "linux")]
    linux::step_master_volume(delta);
    #[cfg(not(target_os = "linux"))]
    let _ = delta;
}

pub fn set_master_muted(muted: bool) {
    #[cfg(target_os = "linux")]
    linux::set_master_muted(muted);
    #[cfg(not(target_os = "linux"))]
    let _ = muted;
}

pub fn set_mic_muted(muted: bool) {
    #[cfg(target_os = "linux")]
    linux::set_mic_muted(muted);
    #[cfg(not(target_os = "linux"))]
    let _ = muted;
}

pub fn set_streams_volume(streams: &[u32], percent: u16) {
    #[cfg(target_os = "linux")]
    linux::set_streams_volume(streams, percent.min(150));
    #[cfg(not(target_os = "linux"))]
    let _ = (streams, percent);
}

pub fn set_streams_muted(streams: &[u32], muted: bool) {
    #[cfg(target_os = "linux")]
    linux::set_streams_muted(streams, muted);
    #[cfg(not(target_os = "linux"))]
    let _ = (streams, muted);
}

fn parse_percent(text: &str) -> Option<u16> {
    text.trim().strip_suffix('%')?.trim().parse::<u16>().ok()
}

fn average_channel_volume(volume: &Value) -> u16 {
    let Some(map) = volume.as_object() else {
        return 0;
    };
    let mut sum = 0u32;
    let mut count = 0u32;
    for channel in map.values() {
        if let Some(pct) = channel
            .get("value_percent")
            .and_then(Value::as_str)
            .and_then(parse_percent)
        {
            sum += u32::from(pct);
            count += 1;
        }
    }
    if count == 0 { 0 } else { (sum / count) as u16 }
}

fn parse_sinks(json: &str) -> Vec<SinkEntry> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.to_owned();
            let volume = item.get("volume").map(average_channel_volume).unwrap_or(0);
            let muted = item.get("mute").and_then(Value::as_bool).unwrap_or(false);
            Some(SinkEntry {
                name,
                volume,
                muted,
            })
        })
        .collect()
}

fn parse_sink_inputs(json: &str) -> Vec<SinkInputEntry> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            let index = item.get("index")?.as_u64()? as u32;
            let props = item.get("properties");
            let name = props
                .and_then(|p| p.get("application.name"))
                .and_then(Value::as_str)
                .or_else(|| props.and_then(|p| p.get("media.name")).and_then(Value::as_str))
                .unwrap_or("App")
                .to_owned();
            let binary = props
                .and_then(|p| p.get("application.process.binary"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let pid = props
                .and_then(|p| p.get("application.process.id"))
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u32>().ok());
            let role = props
                .and_then(|p| p.get("media.role"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let volume = item.get("volume").map(average_channel_volume).unwrap_or(100);
            let muted = item.get("mute").and_then(Value::as_bool).unwrap_or(false);
            let corked = item.get("corked").and_then(Value::as_bool).unwrap_or(false);
            Some(SinkInputEntry {
                index,
                name,
                binary,
                pid,
                volume,
                muted,
                corked,
                role,
            })
        })
        .collect()
}

fn parse_mute_text(text: &str) -> Option<bool> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("yes") {
        Some(true)
    } else if lower.contains("no") {
        Some(false)
    } else {
        None
    }
}

fn group_apps(entries: &[SinkInputEntry], game_pids: &[u32]) -> Vec<AppAudio> {
    let mut apps: Vec<AppAudio> = Vec::new();
    for entry in entries
        .iter()
        .filter(|e| !e.corked && e.role != "event")
    {
        let is_game = entry.pid.is_some_and(|pid| game_pids.contains(&pid));
        if let Some(existing) = apps
            .iter_mut()
            .find(|a| a.name == entry.name && a.is_game == is_game)
        {
            existing.streams.push(entry.index);
            existing.muted &= entry.muted;
        } else {
            apps.push(AppAudio {
                name: entry.name.clone(),
                binary: entry.binary.clone(),
                volume: entry.volume,
                muted: entry.muted,
                streams: vec![entry.index],
                is_game,
            });
        }
    }
    apps.sort_by_key(|a| !a.is_game);
    apps
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    fn pactl(args: &[&str]) -> Option<String> {
        let mut cmd = if std::path::Path::new("/.flatpak-info").is_file() {
            let mut c = Command::new("flatpak-spawn");
            c.args(["--host", "pactl"]);
            c
        } else {
            Command::new("pactl")
        };
        let out = cmd
            .args(args)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn read(game_pids: &[u32]) -> Option<AudioState> {
        let sinks = parse_sinks(&pactl(&["-f", "json", "list", "sinks"])?);
        let default_name = pactl(&["get-default-sink"])
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        let default_sink = sinks
            .iter()
            .find(|s| s.name == default_name)
            .or_else(|| sinks.first());
        let (volume, muted) = default_sink.map_or((0, false), |s| (s.volume, s.muted));
        let mic_muted = pactl(&["get-source-mute", "@DEFAULT_SOURCE@"])
            .and_then(|s| parse_mute_text(&s));
        let inputs = pactl(&["-f", "json", "list", "sink-inputs"])
            .map(|s| parse_sink_inputs(&s))
            .unwrap_or_default();
        let apps = group_apps(&inputs, game_pids);
        Some(AudioState {
            volume,
            muted,
            mic_muted,
            apps,
        })
    }

    pub fn game_audio_names(game_pids: &[u32]) -> Vec<String> {
        if game_pids.is_empty() {
            return Vec::new();
        }
        let inputs = pactl(&["-f", "json", "list", "sink-inputs"])
            .map(|s| parse_sink_inputs(&s))
            .unwrap_or_default();
        let mut names = Vec::new();
        for entry in inputs {
            if entry.pid.is_some_and(|pid| game_pids.contains(&pid)) {
                let candidate = if !entry.binary.is_empty() {
                    entry.binary
                } else {
                    entry.name
                };
                if !candidate.is_empty() && !names.contains(&candidate) {
                    names.push(candidate);
                }
            }
        }
        names
    }

    pub fn set_master_volume(percent: u16) {
        let _ = pactl(&["set-sink-volume", "@DEFAULT_SINK@", &format!("{percent}%")]);
        let _ = pactl(&["set-sink-mute", "@DEFAULT_SINK@", "0"]);
    }

    pub fn step_master_volume(delta: i8) {
        let arg = if delta >= 0 {
            format!("+{}%", delta.saturating_mul(5))
        } else {
            format!("-{}%", delta.unsigned_abs().saturating_mul(5))
        };
        let _ = pactl(&["set-sink-volume", "@DEFAULT_SINK@", &arg]);
    }

    pub fn set_master_muted(muted: bool) {
        let _ = pactl(&["set-sink-mute", "@DEFAULT_SINK@", if muted { "1" } else { "0" }]);
    }

    pub fn set_mic_muted(muted: bool) {
        let _ = pactl(&[
            "set-source-mute",
            "@DEFAULT_SOURCE@",
            if muted { "1" } else { "0" },
        ]);
    }

    pub fn set_streams_volume(streams: &[u32], percent: u16) {
        for index in streams {
            let idx = index.to_string();
            let _ = pactl(&["set-sink-input-volume", &idx, &format!("{percent}%")]);
            let _ = pactl(&["set-sink-input-mute", &idx, "0"]);
        }
    }

    pub fn set_streams_muted(streams: &[u32], muted: bool) {
        let flag = if muted { "1" } else { "0" };
        for index in streams {
            let _ = pactl(&["set-sink-input-mute", &index.to_string(), flag]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_sinks_and_groups_game_before_other_apps() {
        let sinks = parse_sinks(
            r#"[{"name":"alsa_out","mute":false,"volume":{"front-left":{"value_percent":"80%"},"front-right":{"value_percent":"84%"}}}]"#,
        );
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].volume, 82);
        assert!(!sinks[0].muted);

        let inputs = parse_sink_inputs(
            r#"[
                {"index":1,"mute":false,"corked":false,"volume":{"fl":{"value_percent":"70%"}},"properties":{"application.name":"Firefox","application.process.binary":"firefox","application.process.id":"200"}},
                {"index":2,"mute":false,"corked":false,"volume":{"fl":{"value_percent":"95%"}},"properties":{"application.name":"Elden Ring","application.process.binary":"eldenring.exe","application.process.id":"500"}},
                {"index":3,"mute":false,"corked":true,"volume":{"fl":{"value_percent":"50%"}},"properties":{"application.name":"Paused","application.process.id":"600"}}
            ]"#,
        );
        let apps = group_apps(&inputs, &[500]);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "Elden Ring");
        assert!(apps[0].is_game);
        assert_eq!(apps[1].name, "Firefox");
        assert!(!apps[1].is_game);
        assert_eq!(parse_mute_text("Mute: yes\n"), Some(true));
        assert_eq!(parse_mute_text("Mute: no\n"), Some(false));
    }
}
