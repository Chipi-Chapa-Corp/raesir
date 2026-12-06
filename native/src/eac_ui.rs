use crate::{
    Launcher,
    views::{modal, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::eac_setup::{CheckCategory, EacReport};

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

        modal(42., |panel| {
            panel
                .max_h(relative(0.85))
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
                                .gap(rems(0.2))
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
                            .py(rems(1.))
                            .text_color(rgb(0xb4c0ba))
                            .child("Checking host security settings…"),
                    )
                })
                .when_some(state.error.clone(), |d, error| {
                    d.child(
                        div()
                            .p(rems(0.75))
                            .rounded(rems(0.8))
                            .bg(rgba(0xff6b6b33))
                            .text_color(rgb(0xffb4b4))
                            .text_size(rems(0.95))
                            .whitespace_normal()
                            .child(error),
                    )
                })
                .when_some(state.status_note.clone(), |d, note| {
                    d.child(
                        div()
                            .p(rems(0.75))
                            .rounded(rems(0.8))
                            .bg(rgba(0x9ff4bc22))
                            .text_color(rgb(0x9ff4bc))
                            .text_size(rems(0.95))
                            .whitespace_normal()
                            .child(note),
                    )
                })
                .when_some(report, |d, report| {
                    let has_kernel_step =
                        !report.missing_kargs.is_empty() || !report.staged_kargs.is_empty();
                    let kernel_applied =
                        report.missing_kargs.is_empty() && !report.staged_kargs.is_empty();
                    let bios_checks: Vec<_> = report
                        .checks
                        .iter()
                        .filter(|c| c.category == CheckCategory::Bios)
                        .collect();
                    let feature_checks: Vec<_> = report
                        .checks
                        .iter()
                        .filter(|c| c.category == CheckCategory::KernelFeature)
                        .collect();
                    let has_reboot_step = !report.ready
                        && (report.reboot_to_bios || report.needs_reboot() || has_kernel_step);
                    let reboot_step_num = if has_kernel_step { 2 } else { 1 };

                    d.when(report.ready, |d| {
                        d.child(
                            div()
                                .p(rems(0.85))
                                .rounded(rems(0.9))
                                .bg(rgba(0x9ff4bc22))
                                .text_color(rgb(0x9ff4bc))
                                .child("All security checks passed."),
                        )
                    })
                    .when(!report.ready, |d| {
                        d.child(
                            div()
                                .id("eac-steps-list")
                                .w_full()
                                .max_h(rems(32.))
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&state.scroll)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.65))
                                        .when(has_kernel_step, |d| {
                                            let apply_cmd = report.apply_command_display.clone();
                                            let copy_cmd = apply_cmd.clone();
                                            let can_apply = !report.missing_kargs.is_empty()
                                                && report.bootloader.supports_auto_apply();
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(rems(0.5))
                                                    .p(rems(0.85))
                                                    .rounded(rems(0.9))
                                                    .bg(rgba(0xffffff0f))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(rems(0.6))
                                                            .child(
                                                                div()
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child("1. Apply kernel settings"),
                                                            )
                                                            .when(kernel_applied, |d| {
                                                                d.child(
                                                                    div()
                                                                        .px(rems(0.5))
                                                                        .py(rems(0.15))
                                                                        .rounded_full()
                                                                        .text_size(rems(0.9))
                                                                        .bg(rgba(0x9ff4bc22))
                                                                        .text_color(rgb(0x9ff4bc))
                                                                        .child("Applied"),
                                                                )
                                                            }),
                                                    )
                                                    .when_some(apply_cmd, |d, cmd| {
                                                        d.child(
                                                            div()
                                                                .p(rems(0.6))
                                                                .rounded(rems(0.6))
                                                                .bg(rgba(0x00000033))
                                                                .font_family("monospace")
                                                                .text_size(rems(0.88))
                                                                .text_color(rgb(0xd7e4dd))
                                                                .whitespace_normal()
                                                                .child(cmd),
                                                        )
                                                    })
                                                    .when(kernel_applied, |d| {
                                                        d.child(
                                                            div()
                                                                .text_size(rems(0.95))
                                                                .text_color(rgb(0xb4c0ba))
                                                                .whitespace_normal()
                                                                .child(format!(
                                                                    "Staged for next boot: {}",
                                                                    report.staged_kargs.join(", ")
                                                                )),
                                                        )
                                                    })
                                                    .when(copy_cmd.is_some() || can_apply, |d| {
                                                        d.child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_end()
                                                                .gap(rems(0.35))
                                                                .when_some(copy_cmd, |d, cmd| {
                                                                    d.child(
                                                                        text_button(
                                                                            "eac-copy-kargs",
                                                                            "Copy",
                                                                        )
                                                                        .bg(rgba(0xffffff12))
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                cx.write_to_clipboard(
                                                                                    ClipboardItem::new_string(
                                                                                        cmd.clone(),
                                                                                    ),
                                                                                );
                                                                                this.notice(
                                                                                    "Copied command to clipboard."
                                                                                        .into(),
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                    )
                                                                })
                                                                .when(can_apply, |d| {
                                                                    d.child(
                                                                        text_button(
                                                                            "eac-apply-kargs",
                                                                            if busy
                                                                                == Some(
                                                                                    EacAction::Applying,
                                                                                )
                                                                            {
                                                                                "Applying…"
                                                                            } else {
                                                                                "Apply"
                                                                            },
                                                                        )
                                                                        .bg(rgba(0x9ff4bc22))
                                                                        .when(busy.is_none(), |d| {
                                                                            d.on_click(cx.listener(
                                                                                |this, _, _, cx| {
                                                                                    this.apply_eac_kernel_args(
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                        }),
                                                                    )
                                                                }),
                                                        )
                                                    }),
                                            )
                                        })
                                        .when(has_reboot_step, |d| {
                                            let to_bios = report.reboot_to_bios;
                                            let title = if to_bios {
                                                format!("{reboot_step_num}. Enable in UEFI and reboot")
                                            } else {
                                                format!("{reboot_step_num}. Reboot to apply")
                                            };
                                            let reboot_label = if busy == Some(EacAction::Rebooting) {
                                                "Rebooting…"
                                            } else if confirm_reboot {
                                                if to_bios {
                                                    "Confirm reboot to UEFI"
                                                } else {
                                                    "Confirm reboot"
                                                }
                                            } else if to_bios {
                                                "Reboot to UEFI"
                                            } else {
                                                "Reboot"
                                            };
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(rems(0.5))
                                                    .p(rems(0.85))
                                                    .rounded(rems(0.9))
                                                    .bg(rgba(0xffffff0f))
                                                    .child(
                                                        div()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(title),
                                                    )
                                                    .when(!to_bios, |d| {
                                                        d.child(
                                                            div()
                                                                .text_size(rems(0.95))
                                                                .text_color(rgb(0xb4c0ba))
                                                                .whitespace_normal()
                                                                .child("Restart to activate the kernel boot settings."),
                                                        )
                                                    })
                                                    .children(bios_checks.iter().map(|check| {
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(rems(0.2))
                                                            .child(
                                                                div()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_size(rems(0.98))
                                                                    .child(check.title),
                                                            )
                                                            .children(check.bios_steps.iter().map(
                                                                |step| {
                                                                    div()
                                                                        .pl(rems(0.65))
                                                                        .text_size(rems(0.92))
                                                                        .text_color(rgb(0xb4c0ba))
                                                                        .whitespace_normal()
                                                                        .child(format!("• {step}"))
                                                                },
                                                            ))
                                                    }))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_end()
                                                            .gap(rems(0.35))
                                                            .child(
                                                                text_button(
                                                                    "eac-reboot",
                                                                    reboot_label,
                                                                )
                                                                .bg(if confirm_reboot {
                                                                    rgba(0xff6b6b33)
                                                                } else if report
                                                                    .missing_kargs
                                                                    .is_empty()
                                                                {
                                                                    rgba(0x9ff4bc22)
                                                                } else {
                                                                    rgba(0xffffff12)
                                                                })
                                                                .when(confirm_reboot, |d| {
                                                                    d.text_color(rgb(0xffb4b4))
                                                                })
                                                                .when(busy.is_none(), |d| {
                                                                    d.on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.trigger_eac_reboot(
                                                                                to_bios, cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                }),
                                                            ),
                                                    ),
                                            )
                                        })
                                        .children(feature_checks.iter().map(|check| {
                                            div()
                                                .flex_none()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.25))
                                                .p(rems(0.85))
                                                .rounded(rems(0.9))
                                                .bg(rgba(0xffffff0f))
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(check.title),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(rems(0.95))
                                                        .text_color(rgb(0xb4c0ba))
                                                        .whitespace_normal()
                                                        .child(check.detail.clone()),
                                                )
                                        })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(rems(0.35))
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
                            .when(report.ready, |d| {
                                d.child(
                                    text_button("eac-done", "Done")
                                        .bg(rgba(0x9ff4bc22))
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
