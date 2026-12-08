use crate::{
    Launcher,
    views::{dialog_actions, modal, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::{
    downloads::format_bytes,
    model::LibraryGame,
    saves::{LastBackupRecord, SaveSnapshot},
};
use std::sync::Arc;

pub(crate) struct SavesModalState {
    pub game: Arc<LibraryGame>,
    pub resolved_name: String,
    pub snapshots: Vec<SaveSnapshot>,
    pub last_backup: Option<LastBackupRecord>,
    pub loading: bool,
    pub busy: bool,
    pub status: Option<String>,
    pub error: Option<String>,
    pub scroll: ScrollHandle,
}

impl Launcher {
    pub(crate) fn open_game_saves(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(game) = self.games.iter().find(|g| g.source.key == key) else {
            return;
        };
        let source = Arc::new(game.source.clone());
        let last_backup = self.backend.last_save_backup(key);
        let resolved_name = last_backup
            .as_ref()
            .map(|r| r.game_name.clone())
            .unwrap_or_else(|| source.title.clone());
        self.game_menu = None;
        self.menu = false;
        self.saves_modal = Some(SavesModalState {
            game: source.clone(),
            resolved_name,
            snapshots: Vec::new(),
            last_backup,
            loading: true,
            busy: false,
            status: None,
            error: None,
            scroll: ScrollHandle::new(),
        });
        self.refresh_game_saves_snapshots(source, cx);
        cx.notify();
    }

    pub(crate) fn close_game_saves(&mut self, cx: &mut Context<Self>) {
        self.saves_modal = None;
        cx.notify();
    }

    fn refresh_game_saves_snapshots(&mut self, game: Arc<LibraryGame>, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let key = game.key.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let status = backend.ludusavi_status();
                    let snaps = backend.list_game_save_snapshots(&game);
                    let last = backend.last_save_backup(&game.key);
                    (status, snaps, last)
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(modal) = this.saves_modal.as_mut() else {
                    return;
                };
                if modal.game.key != key {
                    return;
                }
                modal.loading = false;
                let (ludusavi_status, snaps, last) = result;
                modal.last_backup = last;
                match snaps {
                    Ok((name, list)) => {
                        modal.resolved_name = name;
                        modal.snapshots = list;
                        modal.error = None;
                        if modal.status.is_none() {
                            modal.status = ludusavi_status.version.or_else(|| {
                                ludusavi_status
                                    .binary
                                    .is_none()
                                    .then(|| "Ludusavi will download on first backup".into())
                            });
                        }
                    }
                    Err(err) => {
                        modal.snapshots.clear();
                        if ludusavi_status.binary.is_none() {
                            modal.status = Some("Ludusavi will download on first backup".into());
                            modal.error = None;
                        } else {
                            modal.error = Some(err);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_game_save_backup_now(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.saves_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.status = Some("Backing up saves…".into());
        let game = state.game.clone();
        let key = game.key.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { backend.backup_game_saves(&game, true) })
                .await;
            this.update(cx, |this, cx| {
                let Some(state) = this.saves_modal.as_mut() else {
                    return;
                };
                if state.game.key != key {
                    return;
                }
                state.busy = false;
                if let Some(err) = outcome.error {
                    state.error = Some(err);
                    state.status = None;
                } else if let Some(skip) = outcome.skipped_reason {
                    state.status = Some(skip);
                } else {
                    state.resolved_name = outcome.game_name.clone();
                    state.status = Some(format!(
                        "Backed up {} files ({})",
                        outcome.total_files,
                        format_bytes(outcome.total_bytes)
                    ));
                    let game = state.game.clone();
                    this.refresh_game_saves_snapshots(game, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn run_game_save_restore(&mut self, snapshot_name: String, cx: &mut Context<Self>) {
        let Some(state) = self.saves_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.status = Some(format!("Restoring {snapshot_name}…"));
        let game_name = state.resolved_name.clone();
        let key = state.game.key.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.restore_game_save_snapshot(&game_name, Some(&snapshot_name))
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(state) = this.saves_modal.as_mut() else {
                    return;
                };
                if state.game.key != key {
                    return;
                }
                state.busy = false;
                match result {
                    Ok(res) => {
                        state.status = Some(format!(
                            "Restored {} files ({})",
                            res.restored_files,
                            format_bytes(res.restored_bytes)
                        ));
                    }
                    Err(err) => {
                        state.error = Some(err);
                        state.status = None;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn set_save_interval(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        let mut settings = self.backend.save_settings();
        settings.interval_minutes = minutes;
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = backend.set_save_settings(&settings);
            })
            .detach();
        cx.notify();
    }

    pub(crate) fn saves_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.saves_modal else {
            return div().into_any_element();
        };
        let settings = self.backend.save_settings();
        let interval = settings.interval_minutes;
        let busy = state.busy;
        let title = state.game.title.clone();
        let subtitle = state.last_backup.as_ref().map(|r| {
            format!(
                "Last backup · {} files ({})",
                r.total_files,
                format_bytes(r.total_bytes)
            )
        });
        let status_line = state
            .error
            .clone()
            .or_else(|| state.status.clone());
        let is_error = state.error.is_some();

        modal(30., |panel| {
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("Saves · {title}")),
                        )
                        .child(
                            crate::header::button("close-saves-modal", "close", false).on_click(
                                cx.listener(|this, _, _, cx| this.close_game_saves(cx)),
                            ),
                        ),
                )
                .when_some(subtitle, |d, line| {
                    d.child(
                        div()
                            .text_size(rems(0.95))
                            .text_color(rgb(0xaabbb2))
                            .child(line),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.5))
                        .child(
                            div()
                                .text_size(rems(0.95))
                                .text_color(rgb(0xc8d2cd))
                                .child("While playing"),
                        )
                        .child(div().flex().items_center().gap(rems(0.25)).children(
                            [(None, "Off"), (Some(15), "15m"), (Some(30), "30m"), (Some(60), "60m")]
                                .into_iter()
                                .enumerate()
                                .map(|(idx, (mins, label))| {
                                    let active = interval == mins;
                                    text_button(("save-interval", idx), label)
                                        .px(rems(0.6))
                                        .py(rems(0.3))
                                        .text_size(rems(0.9))
                                        .bg(if active {
                                            rgba(0x9ff4bc28)
                                        } else {
                                            rgba(0xffffff12)
                                        })
                                        .when(active, |d| d.text_color(rgb(0x9ff4bc)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_save_interval(mins, cx);
                                        }))
                                }),
                        )),
                )
                .child(
                    div()
                        .id("save-snapshots-list")
                        .w_full()
                        .max_h(rems(14.))
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .flex()
                        .flex_col()
                        .gap(rems(0.4))
                        .when(state.loading, |d| {
                            d.child(
                                div()
                                    .py(rems(0.6))
                                    .text_size(rems(0.95))
                                    .text_color(rgb(0xaabbb2))
                                    .child("Checking snapshots…"),
                            )
                        })
                        .when(!state.loading && state.snapshots.is_empty(), |d| {
                            d.child(
                                div()
                                    .py(rems(0.6))
                                    .text_size(rems(0.95))
                                    .text_color(rgb(0xaabbb2))
                                    .child("No save snapshots yet."),
                            )
                        })
                        .children(state.snapshots.iter().enumerate().map(|(idx, snap)| {
                            let snap_name = snap.name.clone();
                            let when = snap.when.chars().take(19).collect::<String>().replace('T', " ");
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.6))
                                .px(rems(0.7))
                                .py(rems(0.5))
                                .rounded(rems(0.7))
                                .bg(rgba(0xffffff0f))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.1))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(rems(0.95))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(snap.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(rems(0.85))
                                                .text_color(rgb(0xaabbb2))
                                                .child(match &snap.os {
                                                    Some(os) if !when.is_empty() => format!("{when} · {os}"),
                                                    Some(os) => os.clone(),
                                                    None => when,
                                                }),
                                        ),
                                )
                                .child(
                                    text_button(("restore-save", idx), "Restore")
                                        .px(rems(0.75))
                                        .py(rems(0.35))
                                        .text_size(rems(0.9))
                                        .bg(rgba(0xffffff14))
                                        .when(!busy, |d| {
                                            d.on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_game_save_restore(snap_name.clone(), cx);
                                            }))
                                        }),
                                )
                        })),
                )
                .when_some(status_line, |d, line| {
                    d.child(
                        div()
                            .text_size(rems(0.9))
                            .text_color(if is_error {
                                rgb(0xffb4b4)
                            } else {
                                rgb(0xaabbb2)
                            })
                            .whitespace_normal()
                            .child(line),
                    )
                })
                .child(
                    dialog_actions().child(
                        text_button(
                            "backup-saves-now",
                            if busy { "Working…" } else { "Back up now" },
                        )
                        .bg(rgba(0x9ff4bc22))
                        .when(!busy, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.run_game_save_backup_now(cx);
                            }))
                        }),
                    ),
                )
        })
        .into_any_element()
    }
}
