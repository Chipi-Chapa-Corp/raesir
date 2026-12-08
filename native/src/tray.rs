use futures::channel::mpsc::UnboundedSender;
use image_codec::imageops::FilterType;
use std::sync::{Arc, Mutex};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    Toggle,
    Launch(String),
    Quit,
}

#[derive(Clone, Debug, Default)]
pub struct TrayState {
    pub window_open: bool,
    pub recent_games: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayRow {
    Recent { key: String, title: String },
    Separator,
    ShowHide { window_open: bool },
    Quit,
}

pub const MAX_RECENT_TRAY_GAMES: usize = 5;

pub fn build_rows(state: &TrayState) -> Vec<TrayRow> {
    let mut rows = Vec::new();
    for (key, title) in state.recent_games.iter().take(MAX_RECENT_TRAY_GAMES) {
        rows.push(TrayRow::Recent {
            key: key.clone(),
            title: title.clone(),
        });
    }
    if !rows.is_empty() {
        rows.push(TrayRow::Separator);
    }
    rows.push(TrayRow::ShowHide {
        window_open: state.window_open,
    });
    rows.push(TrayRow::Quit);
    rows
}

pub fn show_hide_label(window_open: bool) -> &'static str {
    if window_open {
        "Hide to tray"
    } else {
        "Show Raesir"
    }
}

pub fn icon_rgba(size: u32) -> (u32, u32, Vec<u8>) {
    let image = image_codec::load_from_memory(include_bytes!("../../build/icon.png"))
        .expect("bundled Raesir icon")
        .resize_exact(size, size, FilterType::Lanczos3)
        .into_rgba8();
    (image.width(), image.height(), image.into_raw())
}

pub struct TrayHandle {
    state: Arc<Mutex<TrayState>>,
    #[cfg(target_os = "linux")]
    inner: linux::PlatformTray,
    #[cfg(windows)]
    inner: windows::PlatformTray,
}

impl TrayHandle {
    pub fn spawn(
        window_open: bool,
        recent_games: Vec<(String, String)>,
        tx: UnboundedSender<TrayCommand>,
    ) -> Option<Self> {
        let state = Arc::new(Mutex::new(TrayState {
            window_open,
            recent_games,
        }));
        #[cfg(target_os = "linux")]
        {
            let inner = linux::PlatformTray::spawn(state.clone(), tx)?;
            Some(Self { state, inner })
        }
        #[cfg(windows)]
        {
            let inner = windows::PlatformTray::spawn(state.clone(), tx)?;
            Some(Self { state, inner })
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (state, tx);
            None
        }
    }

    pub fn set_window_open(&self, open: bool) {
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.window_open == open {
                return;
            }
            state.window_open = open;
        }
        self.refresh();
    }

    pub fn set_recent_games(&self, recent_games: Vec<(String, String)>) {
        let truncated: Vec<_> = recent_games
            .into_iter()
            .take(MAX_RECENT_TRAY_GAMES)
            .collect();
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.recent_games == truncated {
                return;
            }
            state.recent_games = truncated;
        }
        self.refresh();
    }

    fn refresh(&self) {
        #[cfg(any(target_os = "linux", windows))]
        self.inner.refresh();
    }

    pub fn shutdown(&self) {
        #[cfg(any(target_os = "linux", windows))]
        self.inner.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_rows_include_recent_games_separator_toggle_and_quit() {
        let state = TrayState {
            window_open: true,
            recent_games: vec![
                ("steam:400".into(), "Portal".into()),
                ("epic:hades".into(), "Hades".into()),
            ],
        };
        assert_eq!(
            build_rows(&state),
            vec![
                TrayRow::Recent {
                    key: "steam:400".into(),
                    title: "Portal".into(),
                },
                TrayRow::Recent {
                    key: "epic:hades".into(),
                    title: "Hades".into(),
                },
                TrayRow::Separator,
                TrayRow::ShowHide { window_open: true },
                TrayRow::Quit,
            ]
        );
        assert_eq!(show_hide_label(true), "Hide to tray");
        assert_eq!(show_hide_label(false), "Show Raesir");

        let empty = TrayState {
            window_open: false,
            recent_games: vec![],
        };
        assert_eq!(
            build_rows(&empty),
            vec![TrayRow::ShowHide { window_open: false }, TrayRow::Quit]
        );
    }

    #[test]
    fn icon_rgba_scales_bundled_icon() {
        let (w, h, pixels) = icon_rgba(32);
        assert_eq!((w, h), (32, 32));
        assert_eq!(pixels.len(), 32 * 32 * 4);
        assert!(pixels.chunks_exact(4).any(|p| p[3] > 0));
    }
}
