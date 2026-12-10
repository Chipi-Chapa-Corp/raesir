use crate::{
    Launcher,
    views::{action_banner, banner_button, dialog_actions, modal, text_button, wrap_warning_paths},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, TextChanged, text_area};
use raesir_backend::diagnostics::{DiagnosticFix, DiagnosticReport};

pub(crate) struct DiagnosticLogText {
    state: Entity<EditableTextState>,
    _read_only_guard: Subscription,
}

fn diagnostic_log_display_text(report: &DiagnosticReport) -> String {
    if report.log_excerpt.is_empty() {
        "No log output was captured for this launch.".to_owned()
    } else {
        report.log_excerpt.clone()
    }
}

impl Launcher {
    pub(crate) fn show_diagnostic(&mut self, report: DiagnosticReport, cx: &mut Context<Self>) {
        let log_text = diagnostic_log_display_text(&report);
        let expected = log_text.clone();
        let state = cx.new(|cx| EditableTextState::new(StringStorage::from(log_text), cx));
        let guard = cx.subscribe(&state, move |_, state, _: &TextChanged, cx| {
            if state.read(cx).as_str() != expected {
                state.update(cx, |state, cx| state.emplace(&expected, cx));
            }
        });
        self.diagnostic_log_text = Some(DiagnosticLogText {
            state,
            _read_only_guard: guard,
        });
        self.diagnostic_banner = Some(report);
        self.diagnostic_log_open = false;
        self.diagnostic_fixing = false;
        cx.notify();
    }

    pub(crate) fn dismiss_diagnostic(&mut self, cx: &mut Context<Self>) {
        self.diagnostic_banner = None;
        self.diagnostic_log_text = None;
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
                        this.diagnostic_log_text = None;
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
        let copy_text = (!report.log_excerpt.is_empty()).then(|| report.log_excerpt.clone());
        let reveal_path = report.log_path.clone();
        let log_state = self
            .diagnostic_log_text
            .as_ref()
            .map(|entry| entry.state.clone());
        let log_focus = log_state.as_ref().map(|state| state.focus_handle(cx));

        modal(52., |panel| {
            panel
                .max_h(relative(0.85))
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_normal()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.2))
                                .child(format!("Launch log · {}", report.game_title)),
                        )
                        .child(
                            crate::header::button("close-diagnostic-log", "close", false)
                                .flex_none()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.diagnostic_log_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .when(!report.findings.is_empty(), |d| {
                    d.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(rems(0.4))
                            .children(report.findings.iter().map(|finding| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .p(rems(0.65))
                                    .rounded(rems(0.75))
                                    .bg(rgba(0xffcf701a))
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.25))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_color(rgb(0xffcf70))
                                            .whitespace_normal()
                                            .child(wrap_warning_paths(&finding.summary)),
                                    )
                                    .when(!finding.detail.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_color(rgb(0xc8d2cd))
                                                .whitespace_normal()
                                                .child(wrap_warning_paths(&finding.detail)),
                                        )
                                    })
                            })),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .p(rems(0.75))
                        .rounded(rems(0.8))
                        .bg(rgba(0x00000066))
                        .when_some(log_focus, |d, focus| {
                            d.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.focus(&focus, cx);
                            })
                        })
                        .child(
                            text_area("diagnostic-log-body")
                                .when_some(log_state, |el, state| el.state(state.downgrade()))
                                .caret_color(rgb_to_hsla(rgba(0xf0f8f388)))
                                .caret_w(px(1.))
                                .selection_color(rgb_to_hsla(rgba(0xffffff40)))
                                .w_full()
                                .min_w_0()
                                .max_h(rems(20.))
                                .overflow_scroll()
                                .whitespace_nowrap()
                                .font_family("monospace")
                                .line_height(rems(1.4))
                                .text_color(rgb(0xd4e2da)),
                        ),
                )
                .when_some(report.log_path.clone(), |d, path| {
                    d.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .text_color(rgb(0xb4c0ba))
                            .whitespace_normal()
                            .child(wrap_warning_paths(&format!("Saved to {}", path.display()))),
                    )
                })
                .child(
                    dialog_actions()
                        .flex_wrap()
                        .when_some(reveal_path, |d, path| {
                            d.child(text_button("diagnostic-modal-reveal", "Show file").on_click(
                                move |_, _, cx| {
                                    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                                        cx.reveal_path(&path);
                                    }
                                },
                            ))
                        })
                        .when_some(copy_text, |d, text| {
                            d.child(text_button("diagnostic-modal-copy", "Copy").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                    this.notice("Copied launch log to clipboard.".into(), cx);
                                }),
                            ))
                        })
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

#[cfg(test)]
mod tests {
    use super::diagnostic_log_display_text;
    use raesir_backend::diagnostics::DiagnosticReport;

    #[test]
    fn diagnostic_log_display_text_uses_exact_excerpt_or_fallback() {
        let empty = DiagnosticReport {
            game_key: "wargaming:WOT".into(),
            game_title: "World of Tanks".into(),
            exit_code: Some(1),
            elapsed_ms: 200,
            log_path: None,
            log_excerpt: String::new(),
            findings: vec![],
        };
        assert_eq!(
            diagnostic_log_display_text(&empty),
            "No log output was captured for this launch."
        );

        let excerpt = "FileNotFoundError: '/var/home/kitkat/.var/app/dev.raesir.launcher/data/pfx.lock'";
        let populated = DiagnosticReport {
            log_excerpt: excerpt.into(),
            ..empty
        };
        assert_eq!(diagnostic_log_display_text(&populated), excerpt);
    }
}
