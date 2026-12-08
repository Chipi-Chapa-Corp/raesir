use crate::{
    Launcher,
    views::{dialog_actions, modal, setting_switch, text_button},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    backup::snapshot::Info as BackupInfo,
    downloads::format_bytes,
    sync::{SyncSettings, rclone::Provider},
};
use std::path::PathBuf;

pub(crate) struct SyncModalState {
    pub settings: SyncSettings,
    pub busy: bool,
    pub status: Option<String>,
    pub error: Option<String>,
    pub restore_open: bool,
    pub backups: Vec<BackupInfo>,
    pub remote_input: Entity<EditableTextState>,
    pub scroll: ScrollHandle,
}

impl Launcher {
    pub(crate) fn open_sync_modal(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        let settings = self.backend.sync_settings();
        let initial_remote = if settings.provider == Provider::Custom {
            settings.custom_remote.clone()
        } else if settings.provider.is_server() {
            settings.server.host.clone()
        } else {
            settings.folder.clone()
        };
        let remote_input = cx.new(|cx| {
            let mut state = EditableTextState::new(StringStorage::default(), cx);
            if !initial_remote.is_empty() {
                state.emplace(&initial_remote, cx);
            }
            state
        });
        let status = settings.last_summary.clone();
        let error = settings.last_error.clone();
        let backups = self.backend.list_collection_backups();
        self.sync_modal = Some(SyncModalState {
            settings,
            busy: false,
            status,
            error,
            restore_open: false,
            backups,
            remote_input,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(crate) fn close_sync_modal(&mut self, cx: &mut Context<Self>) {
        self.sync_modal = None;
        cx.notify();
    }

    fn persist_sync_settings(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.sync_modal.as_mut() else {
            return;
        };
        let input_text = state.remote_input.read(cx).as_str().trim().to_owned();
        if state.settings.provider == Provider::Custom {
            state.settings.custom_remote = input_text;
        } else if state.settings.provider.is_server() {
            state.settings.server.host = input_text;
        }
        let settings = state.settings.clone();
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = backend.set_sync_settings(&settings);
            })
            .detach();
    }

    fn cycle_sync_provider(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.sync_modal.as_mut() else {
            return;
        };
        let idx = Provider::ALL
            .iter()
            .position(|&p| p == state.settings.provider)
            .unwrap_or(0);
        let next = Provider::ALL[(idx + 1) % Provider::ALL.len()];
        state.settings.provider = next;
        let text = match next {
            Provider::Custom => state.settings.custom_remote.clone(),
            p if p.is_server() => state.settings.server.host.clone(),
            _ => state.settings.folder.clone(),
        };
        state
            .remote_input
            .update(cx, |input, cx| input.emplace(&text, cx));
        self.persist_sync_settings(cx);
        cx.notify();
    }

    fn choose_sync_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose sync & backups folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = paths.await;
            this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                    && let Some(state) = this.sync_modal.as_mut()
                {
                    let path_str = path.to_string_lossy().into_owned();
                    state.settings.folder = path_str;
                    state.error = None;
                    let settings = state.settings.clone();
                    let backend = this.backend.clone();
                    let _ = backend.set_sync_settings(&settings);
                    state.backups = backend.list_collection_backups();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn connect_rclone_provider(&mut self, cx: &mut Context<Self>) {
        self.persist_sync_settings(cx);
        let Some(state) = self.sync_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.status = Some(format!("Connecting {}…", state.settings.provider.label()));
        let settings = state.settings.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.connect_sync_provider(&settings) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.sync_modal.as_mut() {
                    state.busy = false;
                    match result {
                        Ok(()) => {
                            state.status = Some(format!(
                                "Connected to {}",
                                state.settings.provider.label()
                            ));
                            state.error = None;
                        }
                        Err(err) => {
                            state.error = Some(err);
                            state.status = None;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn trigger_sync_now(&mut self, cx: &mut Context<Self>) {
        self.persist_sync_settings(cx);
        let Some(state) = self.sync_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.status = Some("Syncing…".into());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let sync_res = backend.run_sync();
                    let backups = backend.list_collection_backups();
                    let settings = backend.sync_settings();
                    (sync_res, backups, settings)
                })
                .await;
            this.update(cx, |this, cx| {
                let (sync_res, backups, settings) = result;
                if let Some(state) = this.sync_modal.as_mut() {
                    state.busy = false;
                    state.backups = backups;
                    state.settings = settings;
                    match sync_res {
                        Ok(outcome) => {
                            state.status = Some(outcome.summary_line());
                            state.error = None;
                        }
                        Err(err) => {
                            state.error = Some(err);
                            state.status = None;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn trigger_backup_now(&mut self, cx: &mut Context<Self>) {
        self.persist_sync_settings(cx);
        let Some(state) = self.sync_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.status = Some("Creating snapshot…".into());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let res = backend.create_collection_backup();
                    let backups = backend.list_collection_backups();
                    (res, backups)
                })
                .await;
            this.update(cx, |this, cx| {
                let (res, backups) = result;
                if let Some(state) = this.sync_modal.as_mut() {
                    state.busy = false;
                    state.backups = backups;
                    match res {
                        Ok(outcome) => {
                            let bytes = outcome
                                .summary
                                .as_ref()
                                .map(|s| format_bytes(s.new_bytes))
                                .unwrap_or_default();
                            state.status = Some(format!("Snapshot saved ({bytes} new)"));
                        }
                        Err(err) => {
                            state.error = Some(err);
                            state.status = None;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn trigger_restore_backup(&mut self, snapshot_dir: PathBuf, cx: &mut Context<Self>) {
        let Some(state) = self.sync_modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.status = Some("Verifying SHA-256 and restoring…".into());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.restore_collection_backup(&snapshot_dir) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.sync_modal.as_mut() {
                    state.busy = false;
                    match result {
                        Ok(done) => {
                            state.status = Some(format!(
                                "Restored {} files ({} paths adapted)",
                                done.written, done.rewritten
                            ));
                            state.restore_open = false;
                            state.backups = this.backend.list_collection_backups();
                        }
                        Err(err) => {
                            state.error = Some(err);
                            state.status = None;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn sync_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.sync_modal else {
            return div().into_any_element();
        };
        let busy = state.busy;
        let provider = state.settings.provider;
        let dest_label = state.settings.destination_label();
        let sync_library = state.settings.sync_library;
        let sync_backups = state.settings.sync_backups;
        let sync_saves = state.settings.sync_saves;
        let sync_screenshots = state.settings.sync_screenshots;
        let status_text = state
            .error
            .clone()
            .or_else(|| state.status.clone())
            .or_else(|| {
                state
                    .settings
                    .last_sync_at
                    .as_ref()
                    .map(|t| format!("Last sync: {}", t.chars().take(19).collect::<String>().replace('T', " ")))
            });
        let is_error = state.error.is_some();

        modal(30., |panel| {
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Sync & Backups"),
                        )
                        .child(
                            crate::header::button("close-sync-modal", "close", false).on_click(
                                cx.listener(|this, _, _, cx| this.close_sync_modal(cx)),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .p(rems(0.75))
                        .rounded(rems(0.85))
                        .bg(rgba(0xffffff0f))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.5))
                                .child(
                                    div()
                                        .text_size(rems(0.95))
                                        .text_color(rgb(0xb4c0ba))
                                        .child("Destination"),
                                )
                                .child(
                                    text_button("sync-provider-cycle", provider.label())
                                        .px(rems(0.75))
                                        .py(rems(0.35))
                                        .text_size(rems(0.95))
                                        .bg(rgba(0xffffff14))
                                        .when(!busy, |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.cycle_sync_provider(cx);
                                            }))
                                        }),
                                ),
                        )
                        .when(provider == Provider::Folder, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(rems(0.9))
                                            .text_color(rgb(0xaabbb2))
                                            .child(dest_label.clone()),
                                    )
                                    .child(
                                        text_button("choose-sync-folder", "Browse…")
                                            .px(rems(0.7))
                                            .py(rems(0.35))
                                            .text_size(rems(0.9))
                                            .bg(rgba(0xffffff14))
                                            .when(!busy, |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    this.choose_sync_folder(cx);
                                                }))
                                            }),
                                    ),
                            )
                        })
                        .when(provider == Provider::Custom || provider.is_server(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .px(rems(0.65))
                                            .py(rems(0.4))
                                            .rounded(rems(0.6))
                                            .bg(rgba(0x00000044))
                                            .text_size(rems(0.95))
                                            .child(
                                                text_input("sync-remote-input")
                                                    .state(state.remote_input.downgrade())
                                                    .placeholder(if provider == Provider::Custom {
                                                        "remote:Raesir"
                                                    } else {
                                                        "Server host or URL"
                                                    })
                                                    .placeholder_color(rgb(0x889990))
                                                    .caret_color(rgb_to_hsla(rgb(0xf0f8f3)))
                                                    .selection_color(rgb_to_hsla(rgba(0xffffff40)))
                                                    .caret_blink_interval_500ms()
                                                    .flex_1()
                                                    .min_w_0(),
                                            ),
                                    )
                                    .when(provider.is_server(), |d| {
                                        d.child(
                                            text_button("connect-rclone-server", "Connect")
                                                .px(rems(0.7))
                                                .py(rems(0.35))
                                                .text_size(rems(0.9))
                                                .bg(rgba(0x9ff4bc22))
                                                .when(!busy, |d| {
                                                    d.on_click(cx.listener(|this, _, _, cx| {
                                                        this.connect_rclone_provider(cx);
                                                    }))
                                                }),
                                        )
                                    }),
                            )
                        })
                        .when(provider.is_oauth(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(rems(0.9))
                                            .text_color(rgb(0xaabbb2))
                                            .child(dest_label.clone()),
                                    )
                                    .child(
                                        text_button("connect-rclone-oauth", "Connect")
                                            .px(rems(0.75))
                                            .py(rems(0.35))
                                            .text_size(rems(0.9))
                                            .bg(rgba(0x9ff4bc22))
                                            .when(!busy, |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    this.connect_rclone_provider(cx);
                                                }))
                                            }),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            setting_switch("sync-library-switch", "Library & playtime", sync_library)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(s) = this.sync_modal.as_mut() {
                                        s.settings.sync_library = !s.settings.sync_library;
                                    }
                                    this.persist_sync_settings(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            setting_switch("sync-backups-switch", "Backups", sync_backups)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(s) = this.sync_modal.as_mut() {
                                        s.settings.sync_backups = !s.settings.sync_backups;
                                    }
                                    this.persist_sync_settings(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            setting_switch("sync-saves-switch", "Saves", sync_saves).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(s) = this.sync_modal.as_mut() {
                                        s.settings.sync_saves = !s.settings.sync_saves;
                                    }
                                    this.persist_sync_settings(cx);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            setting_switch(
                                "sync-screenshots-switch",
                                "Screenshots",
                                sync_screenshots,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(s) = this.sync_modal.as_mut() {
                                    s.settings.sync_screenshots = !s.settings.sync_screenshots;
                                }
                                this.persist_sync_settings(cx);
                                cx.notify();
                            })),
                        ),
                )
                .when(state.restore_open, |d| {
                    d.child(
                        div()
                            .id("backup-restore-list")
                            .w_full()
                            .max_h(rems(11.))
                            .overflow_y_scroll()
                            .track_scroll(&state.scroll)
                            .flex()
                            .flex_col()
                            .gap(rems(0.35))
                            .pt(rems(0.4))
                            .border_t_1()
                            .border_color(rgba(0xffffff1a))
                            .when(state.backups.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .py(rems(0.3))
                                        .child(
                                            div()
                                                .text_size(rems(0.9))
                                                .text_color(rgb(0xaabbb2))
                                                .child("No collection snapshots yet."),
                                        )
                                        .child(
                                            text_button("create-snapshot-now", "Snapshot now")
                                                .px(rems(0.65))
                                                .py(rems(0.3))
                                                .text_size(rems(0.9))
                                                .bg(rgba(0xffffff14))
                                                .when(!busy, |d| {
                                                    d.on_click(cx.listener(|this, _, _, cx| {
                                                        this.trigger_backup_now(cx);
                                                    }))
                                                }),
                                        ),
                                )
                            })
                            .children(state.backups.iter().enumerate().map(|(idx, info)| {
                                let path = info.path.clone();
                                let when = info
                                    .created_at
                                    .chars()
                                    .take(19)
                                    .collect::<String>()
                                    .replace('T', " ");
                                let meta = format!(
                                    "{} files · {}",
                                    info.summary.files,
                                    format_bytes(info.summary.bytes)
                                );
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.5))
                                    .px(rems(0.65))
                                    .py(rems(0.45))
                                    .rounded(rems(0.65))
                                    .bg(rgba(0xffffff0f))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(rems(0.9))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(when),
                                            )
                                            .child(
                                                div()
                                                    .text_size(rems(0.82))
                                                    .text_color(rgb(0xaabbb2))
                                                    .child(meta),
                                            ),
                                    )
                                    .child(
                                        text_button(("restore-backup", idx), "Restore")
                                            .px(rems(0.65))
                                            .py(rems(0.3))
                                            .text_size(rems(0.88))
                                            .bg(rgba(0xffffff14))
                                            .when(!busy, |d| {
                                                d.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.trigger_restore_backup(path.clone(), cx);
                                                }))
                                            }),
                                    )
                            })),
                    )
                })
                .when_some(status_text, |d, line| {
                    d.child(
                        div()
                            .text_size(rems(0.88))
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
                    dialog_actions()
                        .child(
                            text_button(
                                "toggle-restore-backups",
                                if state.restore_open { "Hide restore" } else { "Restore…" },
                            )
                            .bg(rgba(0xffffff12))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let backups = this.backend.list_collection_backups();
                                if let Some(s) = this.sync_modal.as_mut() {
                                    s.restore_open = !s.restore_open;
                                    s.backups = backups;
                                }
                                cx.notify();
                            })),
                        )
                        .child(
                            text_button(
                                "sync-now-button",
                                if busy { "Syncing…" } else { "Sync now" },
                            )
                            .bg(rgba(0x9ff4bc22))
                            .when(!busy, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_sync_now(cx);
                                }))
                            }),
                        ),
                )
        })
        .into_any_element()
    }
}
