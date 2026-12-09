use crate::{
    Launcher,
    views::{action_banner, banner_button, dialog_actions, modal, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::diagnostics::{DiagnosticFix, DiagnosticReport};

impl Launcher {
    pub(crate) fn show_diagnostic(&mut self, report: DiagnosticReport, cx: &mut Context<Self>) {
        self.diagnostic_banner = Some(report);
        self.diagnostic_log_open = false;
        self.diagnostic_fixing = false;
        cx.notify();
    }

    pub(crate) fn dismiss_diagnostic(&mut self, cx: &mut Context<Self>) {
        self.diagnostic_banner = None;
        self.diagnostic_log_open = false;
        self.diagnostic_fixing = false;
        cx.notify();
    }

    pub(crate) fn apply_diagnostic_fix_and_retry(
        &mut self,
        report: DiagnosticReport,
        fix: DiagnosticFix,
        cx: &mut Context<Self>,
    ) {
        if self.diagnostic_fixing || self.closing {
            return;
        }
        self.diagnostic_fixing = true;
        let backend = self.backend.clone();
        let game_key = report.game_key.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.apply_diagnostic_fix(&report, &fix) })
                .await;
            this.update(cx, |this, cx| {
                this.diagnostic_fixing = false;
                match result {
                    Ok(msg) => {
                        this.diagnostic_banner = None;
                        this.diagnostic_log_open = false;
                        this.notice(msg, cx);
                        this.dispatch(game_key, "launch", cx);
                    }
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn diagnostic_banner_element(&self, cx: &mut Context<Self>) -> Option<Div> {
        let report = self.diagnostic_banner.as_ref()?;
        let primary = report.primary();
        let cause = match primary {
            Some(finding) => format!("{}: {}", report.game_title, finding.summary),
            None => format!(
                "{} exited after {:.1}s.",
                report.game_title,
                report.elapsed_ms as f64 / 1000.0
            ),
        };
        let fix = primary.and_then(|f| f.fix.clone());
        let report_for_fix = report.clone();
        let fixing = self.diagnostic_fixing;

        Some(
            action_banner(cause)
                .when_some(fix, |banner, fix_action| {
                    banner.child(
                        banner_button(
                            "diagnostic-fix-retry",
                            if fixing { "Fixing…" } else { "Fix & retry" },
                        )
                        .when(!fixing, |btn| {
                            btn.bg(rgba(0xffffff24))
                                .text_color(rgb(0xf0f8f3))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_diagnostic_fix_and_retry(
                                        report_for_fix.clone(),
                                        fix_action.clone(),
                                        cx,
                                    );
                                }))
                        }),
                    )
                })
                .child(banner_button("diagnostic-open-log", "Log").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.diagnostic_log_open = true;
                        cx.notify();
                    },
                )))
                .child(
                    crate::header::button("diagnostic-dismiss", "close", false).on_click(
                        cx.listener(|this, _, _, cx| this.dismiss_diagnostic(cx)),
                    ),
                ),
        )
    }

    pub(crate) fn diagnostic_log_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.diagnostic_log_open {
            return div().into_any_element();
        }
        let Some(report) = &self.diagnostic_banner else {
            return div().into_any_element();
        };
        let report_for_fix = report.clone();
        let primary_fix = report.primary().and_then(|f| f.fix.clone());
        let log_text = if report.log_excerpt.is_empty() {
            "No log output was captured for this launch.".to_owned()
        } else {
            report.log_excerpt.clone()
        };

        modal(38., |panel| {
            panel
                .max_h(relative(0.85))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.2))
                                .child(format!("Launch log · {}", report.game_title)),
                        )
                        .child(
                            crate::header::button("close-diagnostic-log", "close", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.diagnostic_log_open = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .when(!report.findings.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.4))
                            .children(report.findings.iter().map(|finding| {
                                div()
                                    .p(rems(0.65))
                                    .rounded(rems(0.75))
                                    .bg(rgba(0xffcf701a))
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.25))
                                    .child(
                                        div()
                                            .text_size(rems(0.95))
                                            .text_color(rgb(0xffcf70))
                                            .whitespace_normal()
                                            .child(finding.summary.clone()),
                                    )
                                    .when(!finding.detail.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(rems(0.95))
                                                .text_color(rgb(0xc8d2cd))
                                                .whitespace_normal()
                                                .child(finding.detail.clone()),
                                        )
                                    })
                            })),
                    )
                })
                .child(
                    div()
                        .id("diagnostic-log-body")
                        .w_full()
                        .max_h(rems(20.))
                        .overflow_y_scroll()
                        .p(rems(0.75))
                        .rounded(rems(0.8))
                        .bg(rgba(0x00000066))
                        .text_size(rems(0.95))
                        .text_color(rgb(0xd4e2da))
                        .whitespace_normal()
                        .child(log_text),
                )
                .when_some(report.log_path.clone(), |d, path| {
                    d.child(
                        div()
                            .text_size(rems(0.95))
                            .text_color(rgb(0xb4c0ba))
                            .whitespace_normal()
                            .child(format!("Saved to {}", path.display())),
                    )
                })
                .child(
                    dialog_actions()
                        .when_some(primary_fix, |d, fix| {
                            d.child(
                                text_button("diagnostic-modal-fix", fix.label())
                                    .bg(rgba(0xffffff24))
                                    .text_color(rgb(0xf0f8f3))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_diagnostic_fix_and_retry(
                                            report_for_fix.clone(),
                                            fix.clone(),
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(text_button("diagnostic-modal-close", "Close").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.diagnostic_log_open = false;
                                cx.notify();
                            }),
                        )),
                )
        })
        .into_any_element()
    }
}
