use crate::{
    Launcher,
    icons::icon,
    views::modal,
};
use gpui::{prelude::*, *};
use raesir_backend::eac_setup::{BiosInstruction, CheckCategory, EacReport};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EacAction {
    Probing,
    Applying,
    Rebooting,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    Active,
    Done,
    Upcoming,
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

fn step_row(
    number: usize,
    state: StepState,
    has_next: bool,
    body: impl IntoElement,
) -> Div {
    let badge = div()
        .w(rems(1.75))
        .h(rems(1.75))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(rems(0.88))
        .font_weight(FontWeight::BOLD)
        .bg(match state {
            StepState::Done => rgb(0x9ff4bc).into(),
            StepState::Active => rgba(0xdcece4f2),
            StepState::Upcoming => rgba(0xffffff16),
        })
        .text_color(match state {
            StepState::Done => rgb(0x20342a),
            StepState::Active => rgb(0x101010),
            StepState::Upcoming => rgb(0xaabdb4),
        })
        .child(if state == StepState::Done {
            icon("check")
                .size(rems(0.9))
                .text_color(rgb(0x20342a))
                .into_any_element()
        } else {
            number.to_string().into_any_element()
        });

    div()
        .flex()
        .items_stretch()
        .gap(rems(0.95))
        .child(
            div()
                .flex_none()
                .w(rems(1.75))
                .flex()
                .flex_col()
                .items_center()
                .child(badge)
                .when(has_next, |d| {
                    d.child(
                        div()
                            .flex_1()
                            .w(px(2.))
                            .my(rems(0.4))
                            .rounded_full()
                            .bg(if state == StepState::Done {
                                rgba(0x9ff4bc66)
                            } else {
                                rgba(0xffffff16)
                            }),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pb(if has_next { rems(1.35) } else { rems(0.1) })
                .flex()
                .flex_col()
                .gap(rems(0.65))
                .child(body),
        )
}

fn step_pill(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(rems(0.5))
        .rounded_full()
        .px(rems(1.05))
        .py(rems(0.48))
        .cursor_pointer()
        .child(label.into())
}

fn primary_pill(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    step_pill(id, label)
        .bg(rgba(0xdcece4f2))
        .text_color(rgb(0x101010))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(rgba(0xf0f8f3ff)))
}

fn secondary_pill(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    step_pill(id, label)
        .bg(rgba(0xffffff14))
        .hover(|s| s.bg(rgba(0xffffff22)))
}

fn danger_pill(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    step_pill(id, label)
        .bg(rgba(0xff6b6b38))
        .text_color(rgb(0xffc2c2))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(rgba(0xff6b6b52)))
}

fn bios_trail(step: &BiosInstruction) -> Div {
    let last = step.path.len().saturating_sub(1);
    let mut path = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(rems(0.3))
        .text_size(rems(0.9));

    for (idx, segment) in step.path.iter().enumerate() {
        if idx > 0 {
            path = path.child(
                icon("next")
                    .size(rems(0.72))
                    .text_color(rgb(0x6e8077)),
            );
        }
        let is_leaf = idx == last;
        path = path.child(
            div()
                .text_color(if is_leaf { rgb(0xe4efe9) } else { rgb(0x99aba2) })
                .when(is_leaf, |d| d.font_weight(FontWeight::MEDIUM))
                .child(*segment),
        );
    }

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(rems(0.6))
        .child(path)
        .child(
            div()
                .flex_none()
                .px(rems(0.6))
                .py(rems(0.14))
                .rounded_full()
                .bg(rgba(0x9ff4bc22))
                .text_color(rgb(0x9ff4bc))
                .text_size(rems(0.84))
                .font_weight(FontWeight::MEDIUM)
                .child(step.value),
        )
}

impl Launcher {
    pub(crate) fn open_eac_setup(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.game_menu = None;
        self.close_downloads(cx);
        self.eac_modal = Some(EacModalState::loading());
        if self.desktop_pad.visible || self.console.active {
            self.desktop_pad.enter_eac();
        }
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

    pub(crate) fn eac_action_count(&self) -> usize {
        let Some(state) = &self.eac_modal else {
            return 0;
        };
        let Some(report) = &state.report else {
            return 1;
        };
        if report.ready {
            1
        } else {
            let mut n = 1;
            if !report.missing_kargs.is_empty() && report.bootloader.supports_auto_apply() {
                n += 1;
            }
            if report.reboot_to_bios || report.needs_reboot() || !report.staged_kargs.is_empty() {
                n += 1;
            }
            n
        }
    }

    pub(crate) fn activate_eac_action(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(state) = &self.eac_modal else {
            return;
        };
        let Some(report) = state.report.clone() else {
            self.close_eac_setup(cx);
            return;
        };
        if report.ready || idx == 0 {
            if report.ready {
                self.close_eac_setup(cx);
            } else if !report.missing_kargs.is_empty() && report.bootloader.supports_auto_apply() {
                self.apply_eac_kernel_args(cx);
            } else if report.reboot_to_bios || report.needs_reboot() || !report.staged_kargs.is_empty()
            {
                self.trigger_eac_reboot(report.reboot_to_bios, cx);
            } else {
                self.close_eac_setup(cx);
            }
            return;
        }
        if idx == 1 && (report.reboot_to_bios || report.needs_reboot() || !report.staged_kargs.is_empty()) {
            self.trigger_eac_reboot(report.reboot_to_bios, cx);
        } else {
            self.close_eac_setup(cx);
        }
    }

    pub(crate) fn eac_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.eac_modal else {
            return div().into_any_element();
        };
        let busy = state.busy;
        let report = state.report.as_ref();
        let confirm_reboot = state.confirm_reboot;

        modal(43., |panel| {
            panel
                .max_h(relative(0.86))
                .gap(rems(1.35))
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
                                .when_some(
                                    report.map(|r| r.system_summary.clone()),
                                    |d, summary| {
                                        d.child(
                                            div()
                                                .text_size(rems(0.92))
                                                .text_color(rgb(0xaabdb4))
                                                .child(summary),
                                        )
                                    },
                                ),
                        )
                        .child(
                            crate::header::button("close-eac-setup", "close", false)
                                .on_click(cx.listener(|this, _, _, cx| this.close_eac_setup(cx))),
                        ),
                )
                .when(busy == Some(EacAction::Probing) && report.is_none(), |d| {
                    d.child(
                        div()
                            .py(rems(1.))
                            .text_color(rgb(0x9fb0a7))
                            .child("Checking host security settings…"),
                    )
                })
                .when_some(state.error.clone(), |d, error| {
                    d.child(
                        div()
                            .px(rems(0.85))
                            .py(rems(0.6))
                            .rounded(rems(0.75))
                            .bg(rgba(0xff6b6b2c))
                            .text_color(rgb(0xffb4b4))
                            .text_size(rems(0.92))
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
                            .bg(rgba(0x9ff4bc1c))
                            .text_color(rgb(0x9ff4bc))
                            .text_size(rems(0.92))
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

                    let kernel_state = if kernel_applied {
                        StepState::Done
                    } else {
                        StepState::Active
                    };
                    let reboot_state = if !has_kernel_step || kernel_applied {
                        StepState::Active
                    } else {
                        StepState::Upcoming
                    };
                    let reboot_step_num = if has_kernel_step { 2 } else { 1 };
                    let feature_step_num =
                        (has_kernel_step as usize) + (has_reboot_step as usize) + 1;

                    d.when(report.ready, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(1.))
                                .pt(rems(0.25))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.6))
                                        .text_color(rgb(0x9ff4bc))
                                        .child(
                                            icon("check")
                                                .size(rems(1.1))
                                                .text_color(rgb(0x9ff4bc)),
                                        )
                                        .child("All security checks passed."),
                                )
                                .child(primary_pill("eac-done", "Done").on_click(
                                    cx.listener(|this, _, _, cx| this.close_eac_setup(cx)),
                                )),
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
                                        .when(has_kernel_step, |d| {
                                            let apply_cmd = report.apply_command_display.clone();
                                            let copy_cmd = apply_cmd.clone();
                                            let can_apply = !report.missing_kargs.is_empty()
                                                && report.bootloader.supports_auto_apply();
                                            let step_body = div()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.65))
                                                .child(
                                                    div()
                                                        .h(rems(1.75))
                                                        .flex()
                                                        .items_center()
                                                        .gap(rems(0.55))
                                                        .child(
                                                            div()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_size(rems(1.08))
                                                                .child("Apply kernel boot settings"),
                                                        )
                                                        .when(kernel_applied, |d| {
                                                            d.child(
                                                                div()
                                                                    .px(rems(0.55))
                                                                    .py(rems(0.1))
                                                                    .rounded_full()
                                                                    .bg(rgba(0x9ff4bc22))
                                                                    .text_size(rems(0.84))
                                                                    .text_color(rgb(0x9ff4bc))
                                                                    .child("Staged"),
                                                            )
                                                        }),
                                                )
                                                .when_some(apply_cmd, |d, cmd| {
                                                    d.child(
                                                        div()
                                                            .px(rems(0.9))
                                                            .py(rems(0.7))
                                                            .rounded(rems(0.85))
                                                            .bg(rgba(0x00000042))
                                                            .font_family("monospace")
                                                            .text_size(rems(0.86))
                                                            .line_height(rems(1.4))
                                                            .text_color(rgb(0xdce8e1))
                                                            .whitespace_normal()
                                                            .child(cmd),
                                                    )
                                                })
                                                .when(kernel_applied, |d| {
                                                    d.child(
                                                        div()
                                                            .text_size(rems(0.92))
                                                            .text_color(rgb(0xaabdb4))
                                                            .whitespace_normal()
                                                            .child(format!(
                                                                "Ready for next boot: {}",
                                                                report.staged_kargs.join("  ")
                                                            )),
                                                    )
                                                })
                                                .when(can_apply || copy_cmd.is_some(), |d| {
                                                    d.child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(rems(0.45))
                                                            .when(can_apply, |d| {
                                                                let label = if busy
                                                                    == Some(EacAction::Applying)
                                                                {
                                                                    "Applying…"
                                                                } else {
                                                                    "Apply settings"
                                                                };
                                                                d.child(
                                                                    primary_pill(
                                                                        "eac-apply-kargs",
                                                                        label,
                                                                    )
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
                                                            })
                                                            .when_some(copy_cmd, |d, cmd| {
                                                                d.child(
                                                                    secondary_pill(
                                                                        "eac-copy-kargs",
                                                                        "Copy command",
                                                                    )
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
                                                            }),
                                                    )
                                                });
                                            d.child(step_row(
                                                1,
                                                kernel_state,
                                                has_reboot_step || !feature_checks.is_empty(),
                                                step_body,
                                            ))
                                        })
                                        .when(has_reboot_step, |d| {
                                            let to_bios = report.reboot_to_bios;
                                            let title = if to_bios {
                                                "Enable in UEFI, then reboot"
                                            } else {
                                                "Reboot to activate"
                                            };
                                            let reboot_label =
                                                if busy == Some(EacAction::Rebooting) {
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
                                            let reboot_btn = if confirm_reboot {
                                                danger_pill("eac-reboot", reboot_label)
                                            } else if reboot_state == StepState::Active {
                                                primary_pill("eac-reboot", reboot_label)
                                            } else {
                                                secondary_pill("eac-reboot", reboot_label)
                                            };
                                            let step_body = div()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.65))
                                                .child(
                                                    div()
                                                        .h(rems(1.75))
                                                        .flex()
                                                        .items_center()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_size(rems(1.08))
                                                        .child(title),
                                                )
                                                .when(!to_bios, |d| {
                                                    d.child(
                                                        div()
                                                            .text_size(rems(0.95))
                                                            .text_color(rgb(0xaabdb4))
                                                            .whitespace_normal()
                                                            .child("Restart your PC so the new kernel boot settings take effect."),
                                                    )
                                                })
                                                .when(!bios_checks.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(rems(0.55))
                                                            .children(bios_checks.iter().map(
                                                                |check| {
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(rems(0.45))
                                                                        .px(rems(0.9))
                                                                        .py(rems(0.75))
                                                                        .rounded(rems(0.9))
                                                                        .bg(rgba(0xffffff0d))
                                                                        .child(
                                                                            div()
                                                                                .text_size(rems(
                                                                                    0.95,
                                                                                ))
                                                                                .font_weight(
                                                                                    FontWeight::SEMIBOLD,
                                                                                )
                                                                                .text_color(rgb(
                                                                                    0xf0f8f3,
                                                                                ))
                                                                                .child(check.title),
                                                                        )
                                                                        .children(
                                                                            check
                                                                                .bios_steps
                                                                                .iter()
                                                                                .map(bios_trail),
                                                                        )
                                                                },
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(rems(0.45))
                                                        .child(reboot_btn.when(
                                                            busy.is_none(),
                                                            |d| {
                                                                d.on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.trigger_eac_reboot(
                                                                            to_bios, cx,
                                                                        );
                                                                    },
                                                                ))
                                                            },
                                                        )),
                                                );
                                            d.child(step_row(
                                                reboot_step_num,
                                                reboot_state,
                                                !feature_checks.is_empty(),
                                                step_body,
                                            ))
                                        })
                                        .when(!feature_checks.is_empty(), |d| {
                                            let step_body = div()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.55))
                                                .child(
                                                    div()
                                                        .h(rems(1.75))
                                                        .flex()
                                                        .items_center()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_size(rems(1.08))
                                                        .child("Kernel requirements"),
                                                )
                                                .children(feature_checks.iter().map(|check| {
                                                    div()
                                                        .px(rems(0.9))
                                                        .py(rems(0.7))
                                                        .rounded(rems(0.9))
                                                        .bg(rgba(0xffffff0d))
                                                        .text_size(rems(0.92))
                                                        .text_color(rgb(0xaabdb4))
                                                        .whitespace_normal()
                                                        .child(format!(
                                                            "{} — {}",
                                                            check.title, check.detail
                                                        ))
                                                }));
                                            d.child(step_row(
                                                feature_step_num,
                                                StepState::Upcoming,
                                                false,
                                                step_body,
                                            ))
                                        }),
                                ),
                        )
                    })
                })
        })
        .into_any_element()
    }
}
