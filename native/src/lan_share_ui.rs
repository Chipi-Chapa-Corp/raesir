use crate::{
    Launcher,
    console::glyphs::glyph_badge,
    gamepad::Pad,
    icons::icon,
    theme,
    views::{
        choice_chip, danger_button, input_container, modal, primary_button, secondary_button,
        text_button,
    },
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    downloads::format_bytes,
    lan_share::{ExecMode, JobKind, LanShareStatus, SharedFileEntry},
};
use std::time::Duration;

pub(crate) struct LanShareModalState {
    pub status: LanShareStatus,
    pub files: Vec<SharedFileEntry>,
    pub port_input: Entity<EditableTextState>,
    pub snippet_label_input: Entity<EditableTextState>,
    pub snippet_text_input: Entity<EditableTextState>,
    pub scroll: ScrollHandle,
    pub focus: usize,
    pub _poll_task: Option<Task<()>>,
}

impl Launcher {
    pub(crate) fn ensure_lan_share_approval_watcher(&mut self, cx: &mut Context<Self>) {
        if self.lan_share_watch_task.is_some() {
            return;
        }
        self.lan_share_watch_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        let status = this.backend.lan_share_status();
                        if !status.running {
                            if !this.lan_share_pending.is_empty() {
                                this.lan_share_pending.clear();
                                cx.notify();
                            }
                            this.lan_share_watch_task = None;
                            return false;
                        }
                        let pending = this.backend.pending_lan_share_commands();
                        if pending != this.lan_share_pending {
                            this.lan_share_pending = pending;
                            cx.notify();
                        }
                        if this.backend.take_lan_share_library_dirty() {
                            this.start_refresh(false, cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    pub(crate) fn approve_next_lan_command(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.lan_share_pending.first().cloned() else {
            return;
        };
        self.backend.approve_lan_share_command(&job.id);
        self.lan_share_pending.retain(|j| j.id != job.id);
        if let Some(state) = self.lan_share_modal.as_mut() {
            state.status = self.backend.lan_share_status();
        }
        self.notice(
            match job.kind {
                JobKind::Command => format!("Approved: {}", job.command),
                JobKind::SshKey => "SSH key approved.".into(),
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn deny_next_lan_command(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.lan_share_pending.first().cloned() else {
            return;
        };
        self.backend.deny_lan_share_command(&job.id);
        self.lan_share_pending.retain(|j| j.id != job.id);
        if let Some(state) = self.lan_share_modal.as_mut() {
            state.status = self.backend.lan_share_status();
        }
        self.notice(
            match job.kind {
                JobKind::Command => "Remote command denied.",
                JobKind::SshKey => "SSH key denied.",
            }
            .into(),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn render_lan_share_approval_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(job) = self.lan_share_pending.first() else {
            return div().into_any_element();
        };
        let queue_extra = self.lan_share_pending.len().saturating_sub(1);
        let family = self.gamepad_family;
        let is_root = job.as_root;
        let cmd_text = crate::details::wrap_long_words(&job.command);
        let title = match job.kind {
            JobKind::SshKey => "Allow SSH Access With This Key",
            JobKind::Command if is_root => "Approve Root Command",
            JobKind::Command => "Approve Remote Command",
        };

        div()
            .id("lan-share-approval-scrim")
            .absolute()
            .inset_0()
            .bg(rgba(theme::SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .p(rems(1.5))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                theme::ink_panel()
                    .w(rems(36.))
                    .max_w_full()
                    .rounded(rems(1.4))
                    .border_1()
                    .border_color(if is_root {
                        rgba(0xf0717888)
                    } else {
                        rgba(theme::HAIRLINE)
                    })
                    .p(rems(1.25))
                    .flex()
                    .flex_col()
                    .gap(rems(0.85))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.6))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(
                                        icon("warning")
                                            .size(rems(1.3))
                                            .text_color(if is_root {
                                                rgb(theme::DANGER)
                                            } else {
                                                rgb(theme::ACCENT)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(1.25))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child(title),
                                    ),
                            )
                            .when(is_root, |d| {
                                d.child(
                                    div()
                                        .px(rems(0.6))
                                        .py(rems(0.2))
                                        .rounded_full()
                                        .bg(rgba(theme::DANGER_SOFT))
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme::DANGER))
                                        .child("ROOT"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .rounded(rems(0.85))
                            .bg(rgba(0x00000066))
                            .border_1()
                            .border_color(rgba(0xffffff1a))
                            .px(rems(0.9))
                            .py(rems(0.75))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .text_color(rgb(theme::TEXT_HI))
                            .whitespace_normal()
                            .child(cmd_text),
                    )
                    .when(queue_extra > 0, |d| {
                        d.child(
                            div()
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .text_color(rgb(theme::TEXT_DIM))
                                .child(format!("+{queue_extra} more waiting")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(rems(0.6))
                            .child(
                                danger_button("lan-cmd-deny", "Deny")
                                    .child(glyph_badge(family, Pad::B))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.deny_next_lan_command(cx);
                                    })),
                            )
                            .child(
                                primary_button("lan-cmd-approve", "Approve")
                                    .child(
                                        glyph_badge(family, Pad::A)
                                            .bg(rgba(0x0000001f))
                                            .text_color(rgb(theme::ON_PRIMARY)),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.approve_next_lan_command(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn open_lan_share_modal(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.deck.menu_open = false;
        self.deck.qam_open = false;
        let status = self.backend.lan_share_status();
        let files = self.backend.list_lan_share_files();
        let initial_port = status.port.to_string();
        let port_input = cx.new(|cx| {
            let mut state = EditableTextState::new(StringStorage::default(), cx);
            state.emplace(&initial_port, cx);
            state
        });
        let snippet_label_input =
            cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let snippet_text_input =
            cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));

        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(2))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        let Some(state) = this.lan_share_modal.as_mut() else {
                            return false;
                        };
                        let latest = this.backend.lan_share_status();
                        let dirty = this.backend.take_lan_share_library_dirty();
                        if latest.revision != state.status.revision
                            || latest.running != state.status.running
                            || latest.urls != state.status.urls
                        {
                            state.status = latest;
                            state.files = this.backend.list_lan_share_files();
                            cx.notify();
                        }
                        if dirty {
                            this.start_refresh(false, cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });

        if status.running {
            self.ensure_lan_share_approval_watcher(cx);
        }
        self.lan_share_modal = Some(LanShareModalState {
            status,
            files,
            port_input,
            snippet_label_input,
            snippet_text_input,
            scroll: ScrollHandle::new(),
            focus: 0,
            _poll_task: Some(poll_task),
        });
        cx.notify();
    }

    pub(crate) fn close_lan_share_modal(&mut self, cx: &mut Context<Self>) {
        self.lan_share_modal = None;
        cx.notify();
    }

    pub(crate) fn toggle_lan_share(&mut self, cx: &mut Context<Self>) {
        let target = !self.backend.lan_share_status().running;
        match self.backend.set_lan_share_enabled(target) {
            Ok(status) => {
                let running = status.running;
                let notice = if status.running {
                    status
                        .urls
                        .first()
                        .map(|u| format!("LAN Share active at {u}"))
                        .unwrap_or_else(|| "LAN Share started.".into())
                } else {
                    "LAN Share stopped.".into()
                };
                if let Some(modal_state) = self.lan_share_modal.as_mut() {
                    modal_state.status = status;
                    modal_state.files = self.backend.list_lan_share_files();
                }
                if running {
                    self.ensure_lan_share_approval_watcher(cx);
                } else {
                    self.lan_share_pending.clear();
                }
                self.notice(notice, cx);
            }
            Err(err) => {
                self.notice(err, cx);
            }
        }
        cx.notify();
    }

    fn set_lan_share_exec_mode(&mut self, mode: ExecMode, cx: &mut Context<Self>) {
        match self.backend.set_lan_share_exec_mode(mode) {
            Ok(status) => {
                if let Some(modal_state) = self.lan_share_modal.as_mut() {
                    modal_state.status = status;
                }
                self.notice(format!("Command policy: {}", mode.label()), cx);
            }
            Err(err) => self.notice(err, cx),
        }
        cx.notify();
    }

    fn toggle_lan_share_session_only(&mut self, cx: &mut Context<Self>) {
        let next = !self.backend.lan_share_status().session_only;
        match self.backend.set_lan_share_session_only(next) {
            Ok(status) => {
                if let Some(modal_state) = self.lan_share_modal.as_mut() {
                    modal_state.status = status;
                }
            }
            Err(err) => self.notice(err, cx),
        }
        cx.notify();
    }

    fn apply_lan_share_port(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.lan_share_modal.as_ref() else {
            return;
        };
        let raw = state.port_input.read(cx).as_str().trim().to_owned();
        let Ok(port) = raw.parse::<u16>() else {
            self.notice("Port must be a number between 1024 and 65535.".into(), cx);
            return;
        };
        match self.backend.set_lan_share_port(port) {
            Ok(status) => {
                if let Some(state) = self.lan_share_modal.as_mut() {
                    state.status = status;
                }
                self.notice(format!("LAN Share port set to {port}."), cx);
            }
            Err(err) => self.notice(err, cx),
        }
        cx.notify();
    }

    fn choose_lan_share_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose LAN Share folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = paths.await;
            this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                {
                    match this.backend.set_lan_share_dir(path) {
                        Ok(status) => {
                            if let Some(state) = this.lan_share_modal.as_mut() {
                                state.status = status;
                                state.files = this.backend.list_lan_share_files();
                            }
                            this.notice("LAN Share folder updated.".into(), cx);
                        }
                        Err(err) => this.notice(err, cx),
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn add_lan_share_snippet_from_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.lan_share_modal.as_ref() else {
            return;
        };
        let label = state.snippet_label_input.read(cx).as_str().trim().to_owned();
        let text = state.snippet_text_input.read(cx).as_str().trim().to_owned();
        if text.is_empty() {
            self.notice("Enter text to share first.".into(), cx);
            return;
        }
        match self.backend.add_lan_share_snippet(label, text) {
            Ok(_) => {
                if let Some(state) = self.lan_share_modal.as_mut() {
                    state
                        .snippet_label_input
                        .update(cx, |i, cx| i.emplace("", cx));
                    state
                        .snippet_text_input
                        .update(cx, |i, cx| i.emplace("", cx));
                    state.status = self.backend.lan_share_status();
                }
                self.notice("Copy button added to web page.".into(), cx);
            }
            Err(err) => self.notice(err, cx),
        }
        cx.notify();
    }

    fn paste_clipboard_to_lan_share(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        else {
            self.notice("Clipboard is empty.".into(), cx);
            return;
        };
        match self.backend.add_lan_share_snippet(String::new(), text) {
            Ok(_) => {
                if let Some(state) = self.lan_share_modal.as_mut() {
                    state.status = self.backend.lan_share_status();
                }
                self.notice("Clipboard shared to LAN web page.".into(), cx);
            }
            Err(err) => self.notice(err, cx),
        }
        cx.notify();
    }

    pub(crate) fn on_lan_share_modal_pad(
        &mut self,
        pad: crate::gamepad::Pad,
        cx: &mut Context<Self>,
    ) {
        use crate::gamepad::Pad;
        let Some(state) = self.lan_share_modal.as_ref() else {
            return;
        };
        let snippets = state.status.snippets.clone();
        let primary_url = state.status.urls.first().cloned();
        let pin = state.status.session_pin.clone();
        let exec_mode = state.status.exec_mode;
        let share_dir = state.status.share_dir.clone();
        let total = 5 + snippets.len();
        let cur = state.focus.min(total.saturating_sub(1));

        match pad {
            Pad::B => self.close_lan_share_modal(cx),
            Pad::Up | Pad::Left => {
                if let Some(s) = self.lan_share_modal.as_mut() {
                    s.focus = if cur == 0 { total - 1 } else { cur - 1 };
                }
                cx.notify();
            }
            Pad::Down | Pad::Right => {
                if let Some(s) = self.lan_share_modal.as_mut() {
                    s.focus = (cur + 1) % total;
                }
                cx.notify();
            }
            Pad::A => match cur {
                0 => self.toggle_lan_share(cx),
                1 => {
                    if let Some(url) = primary_url {
                        let with_pin = format!("{url}/?pin={pin}");
                        cx.write_to_clipboard(ClipboardItem::new_string(with_pin.clone()));
                        self.notice(format!("Copied {with_pin}"), cx);
                    } else {
                        self.toggle_lan_share(cx);
                    }
                }
                2 => self.toggle_lan_share_session_only(cx),
                3 => self.set_lan_share_exec_mode(exec_mode.next(), cx),
                4 => {
                    cx.reveal_path(&share_dir);
                }
                idx => {
                    if let Some(snippet) = snippets.get(idx - 5) {
                        cx.write_to_clipboard(ClipboardItem::new_string(snippet.text.clone()));
                        self.notice(format!("Copied \"{}\"", snippet.label), cx);
                    }
                }
            },
            _ => {}
        }
    }

    pub(crate) fn lan_share_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.lan_share_modal else {
            return div().into_any_element();
        };
        let status = &state.status;
        let running = status.running;
        let primary_url = status.urls.first().cloned();
        let share_dir = status.share_dir.clone();
        let share_dir_display = share_dir.to_string_lossy().into_owned();
        let focus = (self.console_mode || self.desktop_pad.visible).then_some(state.focus);

        let console_active = self.console_mode;
        modal(46., |panel| {
            panel
                .when(console_active, |p| {
                    p.w(relative(0.86))
                        .max_h(relative(0.92))
                        .gap(rems(0.7))
                })
                .when(!console_active, |p| p.max_h(rems(46.)).gap(rems(0.95)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.6))
                                .child(
                                    icon("wifi")
                                        .size(rems(1.35))
                                        .text_color(if running {
                                            rgb(0x8be0b0)
                                        } else {
                                            rgb(theme::ACCENT)
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(rems(1.35))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child("LAN Share"),
                                ),
                        )
                        .child(
                            crate::console::glyphs::modal_close_button(
                                "lan-share-close",
                                console_active,
                                self.gamepad_family,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.close_lan_share_modal(cx))),
                        ),
                )
                .child(
                div()
                    .id("lan-share-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&state.scroll)
                    .flex()
                    .flex_col()
                    .gap(rems(0.9))
                    .child(
                        div()
                            .id("lan-share-toggle")
                            .rounded(rems(0.85))
                            .px(rems(0.9))
                            .py(rems(0.75))
                            .cursor_pointer()
                            .bg(if focus == Some(0) {
                                rgba(theme::FOCUSED)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(1.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.1))
                                    .child(
                                        div()
                                            .text_size(rems(1.15))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child("Web server running"),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                            .text_color(rgb(theme::TEXT_DIM))
                                            .child("Transfer files, ROMs, keys, and copy buttons over local Wi-Fi"),
                                    ),
                            )
                            .child(theme::filament_switch(running, true))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_lan_share(cx);
                            })),
                    )
                    .when_some(status.last_error.clone(), |d, err| {
                        d.child(
                            div()
                                .rounded(rems(0.75))
                                .bg(rgba(theme::DANGER_SOFT))
                                .px(rems(0.85))
                                .py(rems(0.6))
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .text_color(rgb(theme::DANGER))
                                .child(err),
                        )
                    })
                    .when_some(primary_url.clone(), |d, url| {
                        let pin = status.session_pin.clone();
                        let copy_url = format!("{url}/?pin={pin}");
                        let open_url = format!("{url}/?pin={pin}");
                        let ssh_cmd = status.urls.first().map(|u| {
                            let host = u
                                .trim_start_matches("http://")
                                .split(':')
                                .next()
                                .unwrap_or("127.0.0.1");
                            format!("ssh {}@{}", status.ssh.user, host)
                        });
                        let ssh_active = status.ssh.sshd_active;
                        let ssh_keys = status.ssh.authorized_keys;
                        d.child(
                            div()
                                .rounded(rems(0.9))
                                .bg(if focus == Some(1) {
                                    rgba(theme::FOCUSED)
                                } else {
                                    rgba(theme::INK_ELEVATED)
                                })
                                .px(rems(0.95))
                                .py(rems(0.8))
                                .flex()
                                .flex_col()
                                .gap(rems(0.5))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.65))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.6))
                                                .child(
                                                    div()
                                                        .text_size(rems(1.25))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(theme::TEXT_HI))
                                                        .child(url),
                                                )
                                                .child(
                                                    div()
                                                        .px(rems(0.6))
                                                        .py(rems(0.2))
                                                        .rounded(rems(0.5))
                                                        .bg(rgba(theme::ACCENT_SOFT))
                                                        .text_size(rems(
                                                            crate::CARD_TITLE_FONT_SIZE,
                                                        ))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(theme::ACCENT_HI))
                                                        .child(format!("PIN {pin}")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.45))
                                                .child(
                                                    primary_button("lan-share-copy-url", "Copy URL")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        copy_url.clone(),
                                                                    ),
                                                                );
                                                                this.notice(
                                                                    format!("Copied {copy_url}"),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    secondary_button("lan-share-open-url", "Open")
                                                        .on_click(move |_, _, cx| {
                                                            cx.open_url(&open_url);
                                                        }),
                                                ),
                                        ),
                                )
                                .when_some(ssh_cmd, |d, cmd| {
                                    let copy_ssh = cmd.clone();
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(rems(0.5))
                                            .child(
                                                div()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .text_color(if ssh_active {
                                                        rgb(0x8be0b0)
                                                    } else {
                                                        rgb(theme::TEXT_DIM)
                                                    })
                                                    .child(format!(
                                                        "{cmd}  ·  SSH {} ({ssh_keys} {})",
                                                        if ssh_active { "on" } else { "off" },
                                                        if ssh_keys == 1 { "key" } else { "keys" }
                                                    )),
                                            )
                                            .child(
                                                text_button("lan-share-copy-ssh", "Copy SSH")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                copy_ssh.clone(),
                                                            ),
                                                        );
                                                        this.notice(
                                                            format!("Copied {copy_ssh}"),
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                }),
                        )
                    })
                    .child(
                        div()
                            .id("lan-share-session-only")
                            .rounded(rems(0.85))
                            .px(rems(0.9))
                            .py(rems(0.65))
                            .cursor_pointer()
                            .bg(if focus == Some(2) {
                                rgba(theme::FOCUSED)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(1.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.1))
                                    .child(
                                        div()
                                            .text_size(rems(1.15))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child("Session only"),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                            .text_color(rgb(theme::TEXT_DIM))
                                            .child("Stop on exit and never auto-start when Raesir opens"),
                                    ),
                            )
                            .child(theme::filament_switch(status.session_only, true))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_lan_share_session_only(cx);
                            })),
                    )
                    .child(
                        div()
                            .rounded(rems(0.85))
                            .bg(if focus == Some(3) {
                                rgba(theme::FOCUSED)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .px(rems(0.9))
                            .py(rems(0.75))
                            .flex()
                            .flex_col()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .text_size(rems(1.15))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child("Remote command policy"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(rems(0.45))
                                    .children(ExecMode::ALL.into_iter().map(|mode| {
                                        let active = status.exec_mode == mode;
                                        choice_chip(
                                            ("lan-exec-mode", mode as usize),
                                            mode.label(),
                                            active,
                                        )
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_lan_share_exec_mode(mode, cx);
                                        }))
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                    .text_color(rgb(theme::TEXT_DIM))
                                    .child(status.exec_mode.description()),
                            ),
                    )
                    .child(
                        div()
                            .rounded(rems(0.85))
                            .bg(if focus == Some(4) {
                                rgba(theme::FOCUSED)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .px(rems(0.85))
                            .py(rems(0.7))
                            .flex()
                            .flex_col()
                            .gap(rems(0.6))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.6))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::TEXT_HI))
                                                    .child("Share folder"),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .text_color(rgb(theme::TEXT_DIM))
                                                    .child(share_dir_display),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.4))
                                            .child(
                                                text_button("lan-share-choose-dir", "Choose")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.choose_lan_share_folder(cx);
                                                    })),
                                            )
                                            .child(
                                                text_button("lan-share-reveal-dir", "Open").on_click(
                                                    move |_, _, cx| {
                                                        cx.reveal_path(&share_dir);
                                                    },
                                                ),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.6))
                                    .child(
                                        div()
                                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child("Port"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.45))
                                            .child(
                                                input_container().w(rems(7.5)).child(
                                                    text_input("lan-share-port-input")
                                                        .state(state.port_input.downgrade())
                                                        .text_size(rems(
                                                            crate::CARD_TITLE_FONT_SIZE,
                                                        ))
                                                        .text_color(rgb(theme::TEXT_HI)),
                                                ),
                                            )
                                            .child(
                                                text_button("lan-share-apply-port", "Apply")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.apply_lan_share_port(cx);
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.55))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(rems(1.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_HI))
                                            .child("Clipboard & Copy Buttons"),
                                    )
                                    .child(
                                        secondary_button(
                                            "lan-share-paste-clip",
                                            "Share Clipboard",
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.paste_clipboard_to_lan_share(cx);
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.45))
                                    .child(
                                        input_container().w(rems(11.5)).child(
                                            text_input("lan-share-snippet-label-input")
                                                .state(state.snippet_label_input.downgrade())
                                                .placeholder("Label")
                                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                .text_color(rgb(theme::TEXT_HI)),
                                        ),
                                    )
                                    .child(
                                        input_container().flex_1().child(
                                            text_input("lan-share-snippet-text-input")
                                                .state(state.snippet_text_input.downgrade())
                                                .placeholder("Text, link, or command…")
                                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                .text_color(rgb(theme::TEXT_HI)),
                                        ),
                                    )
                                    .child(
                                        primary_button("lan-share-add-snippet", "Add")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.add_lan_share_snippet_from_inputs(cx);
                                            })),
                                    ),
                            )
                            .children(status.snippets.iter().enumerate().map(|(i, snippet)| {
                                let copy_text = snippet.text.clone();
                                let copy_label = snippet.label.clone();
                                let del_id = snippet.id.clone();
                                let row_focused = focus == Some(5 + i);
                                div()
                                    .id(("lan-snippet-row", i))
                                    .rounded(rems(0.8))
                                    .bg(if row_focused {
                                        rgba(theme::FOCUSED)
                                    } else {
                                        rgba(theme::INK_ELEVATED)
                                    })
                                    .px(rems(0.8))
                                    .py(rems(0.6))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.6))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::TEXT_HI))
                                                    .child(snippet.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .text_color(rgb(theme::TEXT_DIM))
                                                    .child(snippet.text.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.35))
                                            .child(
                                                secondary_button(("lan-snippet-copy", i), "Copy")
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            cx.write_to_clipboard(
                                                                ClipboardItem::new_string(
                                                                    copy_text.clone(),
                                                                ),
                                                            );
                                                            this.notice(
                                                                format!("Copied \"{copy_label}\""),
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                text_button(("lan-snippet-del", i), "×")
                                                    .text_color(rgb(theme::DANGER))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let _ = this
                                                                .backend
                                                                .remove_lan_share_snippet(&del_id);
                                                            if let Some(s) =
                                                                this.lan_share_modal.as_mut()
                                                            {
                                                                s.status = this
                                                                    .backend
                                                                    .lan_share_status();
                                                            }
                                                            cx.notify();
                                                        },
                                                    )),
                                            ),
                                    )
                            })),
                    )
                    .when(!state.files.is_empty() || !status.recent_events.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.45))
                                .child(
                                    div()
                                        .text_size(rems(1.2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child(format!("Shared Files ({})", state.files.len())),
                                )
                                .children(state.files.iter().take(8).enumerate().map(
                                    |(i, entry)| {
                                        let full_path = entry.full_path.clone();
                                        let size_text = if entry.is_dir {
                                            "Folder".to_owned()
                                        } else {
                                            format_bytes(entry.size)
                                        };
                                        div()
                                            .id(("lan-file-row", i))
                                            .rounded(rems(0.75))
                                            .bg(rgba(theme::INK_ELEVATED))
                                            .px(rems(0.8))
                                            .py(rems(0.5))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(rems(0.55))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                                    .child(entry.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(0.5))
                                                    .child(
                                                        div()
                                                            .text_size(rems(
                                                                crate::CARD_TITLE_FONT_SIZE,
                                                            ))
                                                            .text_color(rgb(theme::TEXT_DIM))
                                                            .child(size_text),
                                                    )
                                                    .child(
                                                        text_button(("lan-file-copy", i), "Path")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.write_to_clipboard(
                                                                        ClipboardItem::new_string(
                                                                            full_path.clone(),
                                                                        ),
                                                                    );
                                                                    this.notice(
                                                                        "Path copied.".into(),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                    },
                                )),
                        )
                    }),
            )
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.close_lan_share_modal(cx)),
        )
        .into_any_element()
    }
}
