use super::config::ReplayCodec;
use crate::{details::Media, storage};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    Replay,
    Screenshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameCapture {
    pub id: String,
    pub game_key: String,
    pub game_title: String,
    pub kind: CaptureKind,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<PathBuf>,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<ReplayCodec>,
    #[serde(default)]
    pub lossless: bool,
}

impl GameCapture {
    pub fn to_detail_media(&self) -> Media {
        let title = match self.kind {
            CaptureKind::Replay => {
                let mut parts = vec!["Instant Replay".to_owned()];
                if let Some(secs) = self.duration_secs {
                    parts.push(format!("{secs}s"));
                }
                if self.lossless {
                    parts.push("Lossless".into());
                } else if let Some(codec) = self.codec {
                    parts.push(codec.label().into());
                }
                parts.join(" · ")
            }
            CaptureKind::Screenshot => "Screenshot".into(),
        };
        let preview = match self.kind {
            CaptureKind::Replay => self
                .thumbnail
                .as_ref()
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            CaptureKind::Screenshot => self.path.to_string_lossy().into_owned(),
        };
        Media {
            url: self.path.to_string_lossy().into_owned(),
            preview,
            title,
            video: self.kind == CaptureKind::Replay,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameNote {
    pub id: String,
    pub game_key: String,
    pub text: String,
    pub created_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CaptureIndex {
    captures: Vec<GameCapture>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct NoteIndex {
    notes: Vec<GameNote>,
}

pub fn sanitize_folder_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "Unknown Game".into()
    } else {
        trimmed.chars().take(64).collect()
    }
}

pub fn game_capture_dir(root: &Path, game_title: &str, kind: CaptureKind) -> PathBuf {
    let sub = match kind {
        CaptureKind::Replay => "replays",
        CaptureKind::Screenshot => "screenshots",
    };
    root.join(sanitize_folder_name(game_title)).join(sub)
}

pub fn unique_capture_path(dir: &Path, prefix: &str, ext: &str) -> PathBuf {
    let now = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let candidate = dir.join(format!("{prefix}_{now}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 2..1000 {
        let next = dir.join(format!("{prefix}_{now}_{n}.{ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{prefix}_{now}_{}.{}", uuid::Uuid::new_v4(), ext))
}

pub fn load_captures(data_dir: &Path) -> Vec<GameCapture> {
    let path = data_dir.join("captures.json");
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<CaptureIndex>(&bytes).ok())
        .map(|idx| idx.captures)
        .unwrap_or_default()
}

pub fn register_capture(data_dir: &Path, capture: GameCapture) -> Result<(), String> {
    let mut captures = load_captures(data_dir);
    captures.retain(|existing| existing.path != capture.path);
    captures.insert(0, capture);
    storage::write_json(&data_dir.join("captures.json"), &CaptureIndex { captures })
}

pub fn captures_for_game(data_dir: &Path, game_key: &str) -> Vec<GameCapture> {
    load_captures(data_dir)
        .into_iter()
        .filter(|c| c.game_key == game_key && c.path.is_file())
        .collect()
}

pub fn media_for_game(data_dir: &Path, game_key: &str) -> Vec<Media> {
    captures_for_game(data_dir, game_key)
        .into_iter()
        .map(|c| c.to_detail_media())
        .collect()
}

pub fn move_staged_replay(
    staged_path: &Path,
    save_root: &Path,
    game_title: &str,
) -> Result<PathBuf, String> {
    let dest_dir = game_capture_dir(save_root, game_title, CaptureKind::Replay);
    fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    let ext = staged_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let dest = unique_capture_path(&dest_dir, "Replay", ext);
    if fs::rename(staged_path, &dest).is_err() {
        fs::copy(staged_path, &dest).map_err(|e| format!("Could not move saved replay: {e}"))?;
        let _ = fs::remove_file(staged_path);
    }
    Ok(dest)
}

pub fn load_notes(data_dir: &Path) -> Vec<GameNote> {
    let path = data_dir.join("notes.json");
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<NoteIndex>(&bytes).ok())
        .map(|idx| idx.notes)
        .unwrap_or_default()
}

pub fn notes_for_game(data_dir: &Path, game_key: &str) -> Vec<GameNote> {
    load_notes(data_dir)
        .into_iter()
        .filter(|n| n.game_key == game_key)
        .collect()
}

pub fn add_note(data_dir: &Path, game_key: &str, text: &str) -> Result<GameNote, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Note cannot be empty".into());
    }
    let note = GameNote {
        id: uuid::Uuid::new_v4().to_string(),
        game_key: game_key.to_owned(),
        text: text.to_owned(),
        created_at: unix_now(),
    };
    let mut notes = load_notes(data_dir);
    notes.insert(0, note.clone());
    storage::write_json(&data_dir.join("notes.json"), &NoteIndex { notes })?;
    Ok(note)
}

pub fn delete_note(data_dir: &Path, note_id: &str) -> Result<(), String> {
    let mut notes = load_notes(data_dir);
    notes.retain(|n| n.id != note_id);
    storage::write_json(&data_dir.join("notes.json"), &NoteIndex { notes })
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn associates_replays_and_screenshots_with_game_details_media() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let save_root = dir.path().join("captures");
        let staged = dir.path().join("staged.mkv");
        fs::write(&staged, b"fake video").unwrap();

        let moved = move_staged_replay(&staged, &save_root, "Elden Ring: Shadow!").unwrap();
        assert!(moved.is_file());
        assert!(!staged.exists());
        assert!(moved.to_string_lossy().contains("Elden Ring_ Shadow_"));

        let thumb = moved.with_extension("jpg");
        fs::write(&thumb, b"thumb").unwrap();

        register_capture(
            &data,
            GameCapture {
                id: "cap-1".into(),
                game_key: "steam:1245620".into(),
                game_title: "Elden Ring".into(),
                kind: CaptureKind::Replay,
                path: moved.clone(),
                thumbnail: Some(thumb.clone()),
                created_at: 100,
                duration_secs: Some(30),
                codec: Some(ReplayCodec::Lossless),
                lossless: true,
            },
        )
        .unwrap();

        let media = media_for_game(&data, "steam:1245620");
        assert_eq!(media.len(), 1);
        assert!(media[0].video);
        assert_eq!(media[0].url, moved.to_string_lossy());
        assert_eq!(media[0].preview, thumb.to_string_lossy());
        assert!(media[0].title.contains("Lossless"));
        assert!(media_for_game(&data, "steam:999").is_empty());
    }

    #[test]
    fn persists_and_deletes_per_game_notes() {
        let dir = tempfile::tempdir().unwrap();
        let note = add_note(dir.path(), "steam:440", "Boss weak to lightning").unwrap();
        assert_eq!(notes_for_game(dir.path(), "steam:440").len(), 1);
        assert_eq!(
            notes_for_game(dir.path(), "steam:440")[0].text,
            "Boss weak to lightning"
        );
        assert!(add_note(dir.path(), "steam:440", "   ").is_err());
        delete_note(dir.path(), &note.id).unwrap();
        assert!(notes_for_game(dir.path(), "steam:440").is_empty());
    }
}
