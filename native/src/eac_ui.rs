use crate::{
    Launcher,
    views::{modal, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::eac_setup::{CheckCategory, CheckStatus, EacReport};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EacAction {
    Probing,
    Applying,
    Rebooting,
}

pub(crate) struct EacModalState {
    pub report: Option<EacReport>,
    pub busy: Option<EacAction>,
    pub error: Option<String>,
    pub status_note: Option<String>,
    pub confirm_reboot: bool,
    pub scroll: ScrollHandle,
}

impl EacModalState {
    pub(crate) fn loading() -> Self {
        Self {
            report: None,
            busy: Some(EacAction::Probing),
            error: None,
            status_note: None,
            confirm_reboot: false,
            scroll: ScrollHandle::new(),
        }
    }
}

impl Launcher {
    pub(crate) fn open_eac_setup(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.game_menu = None;
        self.close_downloads(cx);
        self.eac_modal = Some(EacModalState::loading());
        self.probe_eac_setup(cx);
        cx.notify();
    }

    pub(crate) fn close_eac_setup(&mut self, cx: &mut Context<Self>) {
        self.eac_modal = None;
        self.eac_task = None;
        cx.notify();
    }

    pub(crate) fn probe_eac_setup(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.eac_modal {
            state.busy = Some(EacAction::Probing);
            state.error = None;
            state.confirm_reboot = false;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.probe_eac_setup() })
                .await;
            this.update(cx, |this, cx| {
                this.eac_task = None;
                if let Some(state) = &mut this.eac_modal {
                    state.busy = None;
                    match result {
                        Ok(report) => {
                            state.report = Some(report);
                            state.error = None;
                        }
                        Err(error) => {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.eac_task = Some(task);
        cx.notify();
    }

    pub(crate) fn apply_eac_kernel_args(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self
            .eac_modal
            .as_ref()
            .and_then(|state| state.report.clone())
        else {
            return;
        };
        if let Some(state) = &mut self.eac_modal {
            if state.busy.is_some() {
                return;
            }
            state.busy = Some(EacAction::Applying);
            state.error = None;
            state.status_note = None;
            state.confirm_reboot = false;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let msg = backend.apply_eac_kernel_args(&report)?;
                    let updated = backend.probe_eac_setup().ok();
                    Ok::<_, String>((msg, updated))
                })
                .await;
            this.update(cx, |this, cx| {
                this.eac_task = None;
                if let Some(state) = &mut this.eac_modal {
                    state.busy = None;
                    match result {
                        Ok((msg, updated)) => {
                            if let Some(updated) = updated {
                                state.report = Some(updated);
                            }
                            state.status_note = Some(msg);
                            state.error = None;
                        }
                        Err(error) => {
                            state.error = Some(error);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.eac_task = Some(task);
        cx.notify();
    }

    pub(crate) fn trigger_eac_reboot(&mut self, to_bios: bool, cx: &mut Context<Self>) {
        let Some(state) = &mut self.eac_modal else {
            return;
        };
        if state.busy.is_some() {
            return;
        }
        if !state.confirm_reboot {
            state.confirm_reboot = true;
            cx.notify();
            return;
        }
        state.busy = Some(EacAction::Rebooting);
        state.error = None;
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.reboot_host(to_bios) })
                .await;
            this.update(cx, |this, cx| {
                this.eac_task = None;
                if let Some(state) = &mut this.eac_modal {
                    state.busy = None;
                    state.confirm_reboot = false;
                    if let Err(error) = result {
                        state.error = Some(error);
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.eac_task = Some(task);
        cx.notify();
    }

    pub(crate) fn eac_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.eac_modal else {
            return div().into_any_element();
        };
        let busy = state.busy;
        let report = state.report.as_ref();
        let confirm_reboot = state.confirm_reboot;

        let copy_commands: Option<String> = report.and_then(|report| {
            let mut cmds = Vec::new();
            if let Some(apply) = &report.apply_command_display {
                cmds.push(apply.clone());
            }
            if !report.ready && (report.reboot_to_bios || !report.missing_kargs.is_empty() || !report.staged_kargs.is_empty()) {
                cmds.push(report.reboot_command_display.to_owned());
            }
            (!cmds.is_empty()).then(|| cmds.join("\n"))
        });

        modal(46., |panel| {
            panel
                .bg(rgba(0x16161cf2))
                .max_h(relative(0.88))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.25))
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(rems(1.3))
                                        .child("EAC requires security checks"),
                                )
                                .when_some(report.map(|r| r.system_summary.clone()), |d, summary| {
                                    d.child(
                                        div()
                                            .text_size(rems(0.95))
                                            .text_color(rgb(0xb4c0ba))
                                            .child(summary),
                                    )
                                }),
                        )
                        .child(
                            crate::header::button("close-eac-setup", "close", false).on_click(
                                cx.listener(|this, _, _, cx| this.close_eac_setup(cx)),
                            ),
                        ),
                )
                .when(busy == Some(EacAction::Probing) && report.is_none(), |d| {
                    d.child(
                        div()
                            .py(rems(1.2))
                            .text_color(rgb(0xb4c0ba))
                            .child("Checking host security settings…"),
                    )
                })
                .when_some(state.error.clone(), |d, error| {
                    d.child(
                        div()
                            .px(rems(0.85))
                            .py(rems(0.6))
                            .rounded(rems(0.75))
                            .bg(rgba(0xff6b6b28))
                            .text_color(rgb(0xffb4b4))
                            .text_size(rems(0.95))
                            .whitespace_normal()
                            .child(error),
                    )
                })
                .when_some(state.status_note.clone(), |d, note| {
                    d.child(
                        div()
                            .px(rems(0.85))
                            .py(rems(0.6))
                            .rounded(rems(0.75))
                            .bg(rgba(0x9ff4bc20))
                            .text_color(rgb(0x9ff4bc))
                            .text_size(rems(0.95))
                            .whitespace_normal()
                            .child(note),
                    )
                })
                .when_some(report, |d, report| {
                    d.when(report.ready, |d| {
                        d.child(
                            div()
                                .p(rems(0.9))
                                .rounded(rems(0.9))
                                .bg(rgba(0x9ff4bc1c))
                                .text_color(rgb(0x9ff4bc))
                                .child("All Easy Anti-Cheat security checks passed on this host."),
                        )
                    })
                    .when(!report.checks.is_empty(), |d| {
                        let flag_checks: Vec<_> = report
                            .checks
                            .iter()
                            .filter(|c| c.category == CheckCategory::KernelFlag)
                            .collect();
                        let other_checks: Vec<_> = report
                            .checks
                            .iter()
                            .filter(|c| c.category != CheckCategory::KernelFlag)
                            .collect();
                        let all_flags_staged = !flag_checks.is_empty()
                            && flag_checks
                                .iter()
                                .all(|c| c.status == CheckStatus::StagedRebootRequired);
                        d.child(
                            div()
                                .id("eac-checks-list")
                                .w_full()
                                .max_h(rems(22.))
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&state.scroll)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.5))
                                        .when(!flag_checks.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(rems(0.45))
                                                    .p(rems(0.75))
                                                    .rounded(rems(0.8))
                                                    .bg(rgba(0xffffff0f))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(rems(0.5))
                                                            .child(
                                                                div()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .child("Kernel boot flags"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_none()
                                                                    .px(rems(0.45))
                                                                    .py(rems(0.1))
                                                                    .rounded_full()
                                                                    .text_size(rems(0.8))
                                                                    .bg(if all_flags_staged {
                                                                        rgba(0x9ff4bc22)
                                                                    } else {
                                                                        rgba(0xffcf7026)
                                                                    })
                                                                    .text_color(if all_flags_staged {
                                                                        rgb(0x9ff4bc)
                                                                    } else {
                                                                        rgb(0xffcf70)
                                                                    })
                                                                    .child(if all_flags_staged {
                                                                        "Staged · Reboot"
                                                                    } else {
                                                                        "Auto-apply"
                                                                    }),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .gap(rems(0.35))
                                                            .children(flag_checks.iter().map(|check| {
                                                                let staged = check.status
                                                                    == CheckStatus::StagedRebootRequired;
                                                                div()
                                                                    .px(rems(0.45))
                                                                    .py(rems(0.15))
                                                                    .rounded(rems(0.4))
                                                                    .font_family("monospace")
                                                                    .text_size(rems(0.84))
                                                                    .bg(if staged {
                                                                        rgba(0x9ff4bc1c)
                                                                    } else {
                                                                        rgba(0xffffff12)
                                                                    })
                                                                    .text_color(if staged {
                                                                        rgb(0x9ff4bc)
                                                                    } else {
                                                                        rgb(0xe8f2ec)
                                                                    })
                                                                    .child(check.detail.clone())
                                                            })),
                                                    ),
                                            )
                                        })
                                        .children(other_checks.into_iter().map(|check| {
                                            let badge_text = match check.category {
                                                CheckCategory::Bios => "BIOS",
                                                CheckCategory::KernelFeature => "Kernel",
                                                CheckCategory::KernelFlag => "Boot flag",
                                            };
                                            div()
                                                .flex_none()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.3))
                                                .p(rems(0.75))
                                                .rounded(rems(0.8))
                                                .bg(rgba(0xffffff0f))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(rems(0.5))
                                                        .child(
                                                            div()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .child(check.title),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .px(rems(0.45))
                                                                .py(rems(0.1))
                                                                .rounded_full()
                                                                .text_size(rems(0.8))
                                                                .bg(rgba(0xffcf7026))
                                                                .text_color(rgb(0xffcf70))
                                                                .child(badge_text),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(rems(0.92))
                                                        .text_color(rgb(0xb4c0ba))
                                                        .whitespace_normal()
                                                        .child(check.detail.clone()),
                                                )
                                                .when_some(check.bios_hint.clone(), |d, hint| {
                                                    d.child(
                                                        div()
                                                            .px(rems(0.55))
                                                            .py(rems(0.3))
                                                            .rounded(rems(0.5))
                                                            .bg(rgba(0xffffff0c))
                                                            .text_size(rems(0.86))
                                                            .text_color(rgb(0xe2eee7))
                                                            .whitespace_normal()
                                                            .child(hint),
                                                    )
                                                })
                                        })),
                                ),
                        )
                    })
                    .when_some(copy_commands.clone(), |d, commands_text| {
                        let copy_text = commands_text.clone();
                        let apply_cmd = report.apply_command_display.clone();
                        let reboot_cmd = report.reboot_command_display;
                        let reboot_label = if report.reboot_to_bios {
                            "Reboot into BIOS / UEFI"
                        } else {
                            "Reboot to activate kernel flags"
                        };
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.45))
                                .p(rems(0.8))
                                .rounded(rems(0.85))
                                .bg(rgba(0x0000004d))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(rems(0.85))
                                                .text_color(rgb(0xaabbb2))
                                                .child("Host commands"),
                                        )
                                        .child(
                                            text_button("eac-copy-commands", "Copy")
                                                .py(rems(0.25))
                                                .px(rems(0.6))
                                                .text_size(rems(0.85))
                                                .bg(rgba(0xffffff12))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(copy_text.clone()),
                                                    );
                                                    this.notice(
                                                        "Copied commands to clipboard.".into(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                                .when_some(apply_cmd, |d, cmd| {
                                    d.child(
                                        div()
                                            .font_family("monospace")
                                            .text_size(rems(0.88))
                                            .text_color(rgb(0xd7f7e3))
                                            .whitespace_normal()
                                            .child(cmd),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.1))
                                        .child(
                                            div()
                                                .font_family("monospace")
                                                .text_size(rems(0.88))
                                                .text_color(rgb(0xc6d8cf))
                                                .whitespace_normal()
                                                .child(reboot_cmd),
                                        )
                                        .child(
                                            div()
                                                .text_size(rems(0.8))
                                                .text_color(rgb(0x8fa399))
                                                .child(reboot_label),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap(rems(0.5))
                            .child(
                                text_button(
                                    "eac-recheck",
                                    if busy == Some(EacAction::Probing) {
                                        "Checking…"
                                    } else {
                                        "Recheck"
                                    },
                                )
                                .bg(rgba(0xffffff12))
                                .when(busy.is_none(), |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.probe_eac_setup(cx);
                                    }))
                                }),
                            )
                            .when(
                                !report.missing_kargs.is_empty()
                                    && report.bootloader.supports_auto_apply(),
                                |d| {
                                    d.child(
                                        text_button(
                                            "eac-apply-kargs",
                                            if busy == Some(EacAction::Applying) {
                                                "Applying…"
                                            } else {
                                                "Apply kernel settings"
                                            },
                                        )
                                        .bg(rgba(0x9ff4bc28))
                                        .text_color(rgb(0xdffbe8))
                                        .when(busy.is_none(), |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_eac_kernel_args(cx);
                                            }))
                                        }),
                                    )
                                },
                            )
                            .when(
                                !report.ready
                                    && (report.reboot_to_bios
                                        || report.needs_reboot()
                                        || !report.missing_kargs.is_empty()),
                                |d| {
                                    let to_bios = report.reboot_to_bios;
                                    let label = if busy == Some(EacAction::Rebooting) {
                                        "Rebooting…"
                                    } else if confirm_reboot {
                                        if to_bios {
                                            "Confirm reboot to BIOS"
                                        } else {
                                            "Confirm reboot"
                                        }
                                    } else if to_bios {
                                        "Reboot to BIOS"
                                    } else {
                                        "Reboot"
                                    };
                                    d.child(
                                        text_button("eac-reboot", label)
                                            .bg(if confirm_reboot {
                                                rgba(0xff6b6b38)
                                            } else if report.missing_kargs.is_empty() {
                                                rgba(0x9ff4bc28)
                                            } else {
                                                rgba(0xffffff16)
                                            })
                                            .when(confirm_reboot, |d| {
                                                d.text_color(rgb(0xffb4b4))
                                            })
                                            .when(busy.is_none(), |d| {
                                                d.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.trigger_eac_reboot(to_bios, cx);
                                                }))
                                            }),
                                    )
                                },
                            )
                            .when(report.ready, |d| {
                                d.child(
                                    text_button("eac-done", "Done")
                                        .bg(rgba(0x9ff4bc28))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_eac_setup(cx);
                                        })),
                                )
                            }),
                    )
                })
        })
        .into_any_element()
    }
}
