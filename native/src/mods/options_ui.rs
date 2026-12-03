//! Install options for mods with a FOMOD or BAIN installer.
use super::*;
use crate::views::{dialog_actions, modal, text_button};
use profile_ui::Dialog;
use raesir_backend::mods::fomod::{Choice, Pick, Usability};

fn pick_hint(pick: Pick) -> &'static str {
    match pick {
        Pick::One => "Choose one",
        Pick::AtMostOne => "Choose one or none",
        Pick::AtLeastOne => "Choose at least one",
        Pick::All => "All included",
        Pick::Any => "Choose any",
    }
}

fn marker(pick: Pick, selected: bool) -> Div {
    let round = matches!(pick, Pick::One | Pick::AtMostOne);
    div()
        .flex_none()
        .size(rems(1.2))
        .flex()
        .items_center()
        .justify_center()
        .border_2()
        .border_color(rgba(0xffffff80))
        .when(round, |d| d.rounded_full())
        .when(!round, |d| d.rounded(rems(0.3)))
        .when(selected, |d| {
            d.bg(rgb(0xf0f8f3)).border_color(rgb(0xf0f8f3)).child(
                div()
                    .size(rems(0.5))
                    .bg(rgb(0x101010))
                    .when(round, |d| d.rounded_full())
                    .when(!round, |d| d.rounded(rems(0.1))),
            )
        })
}

fn tag(usability: Usability) -> Option<&'static str> {
    match usability {
        Usability::Required => Some("Required"),
        Usability::Recommended => Some("Recommended"),
        Usability::NotUsable => Some("Not available"),
        Usability::CouldBeUsable => Some("May not work"),
        Usability::Optional => None,
    }
}

impl ModBrowser {
    /// Show install errors, or open the options dialog when the archive is
    /// waiting for the user's FOMOD or BAIN choices.
    pub(super) fn install_failed(&mut self, error: String, cx: &mut Context<Self>) {
        let Some(session) = raesir_backend::mods::fomod::pending(&error).map(str::to_owned) else {
            self.error = Some(error);
            return;
        };
        self.loading = true;
        self.error = None;
        let backend = self.backend.clone();
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let id = session.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.install_options(&game, &id) })
                .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(wizard) => {
                        this.details = None;
                        this.dialog = Some(Dialog::Options {
                            session,
                            wizard,
                            step: 0,
                            focus: None,
                        });
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn move_options_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(Dialog::Options {
            wizard,
            step,
            focus,
            ..
        }) = &mut self.dialog
        {
            let last = wizard.steps().len().saturating_sub(1);
            *step = if forward {
                (*step + 1).min(last)
            } else {
                step.saturating_sub(1)
            };
            *focus = None;
        }
        cx.notify();
    }

    fn cancel_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Options { session, .. }) = self.dialog.take() {
            let backend = self.backend.clone();
            cx.background_executor()
                .spawn(async move { backend.discard_install_options(&session) })
                .detach();
        }
        self.error = None;
        self.restore_focus(window, cx);
        cx.notify();
    }

    pub(super) fn submit_options(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let Some(Dialog::Options {
            session,
            wizard,
            step,
            ..
        }) = &self.dialog
        else {
            return;
        };
        if *step + 1 < wizard.steps().len() {
            self.move_options_step(true, cx);
            return;
        }
        let (session, choices) = (session.clone(), wizard.choices());
        let backend = self.backend.clone();
        let game = self.game.clone();
        self.loading = true;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.install_with_options(&game, &session, &choices) })
                .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(profile) => {
                        this.dialog = None;
                        this.apply_modde_profile(profile, cx);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn options_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Dialog::Options {
            wizard,
            step,
            focus,
            ..
        }) = &self.dialog
        else {
            return div().into_any_element();
        };
        let steps = wizard.steps();
        let index = (*step).min(steps.len().saturating_sub(1));
        let current = steps.get(index);
        let last = index + 1 >= steps.len();
        let detail: Option<&Choice> = current.and_then(|s| {
            focus
                .and_then(|(g, c)| s.groups.get(g)?.choices.get(c))
                .or_else(|| {
                    s.groups
                        .iter()
                        .flat_map(|g| &g.choices)
                        .find(|c| c.selected)
                })
        });
        let title = if wizard.title.is_empty() {
            "Install options".to_owned()
        } else {
            wizard.title.clone()
        };
        let subtitle = current.map(|s| {
            if steps.len() > 1 {
                format!("Step {} of {} · {}", index + 1, steps.len(), s.name)
            } else {
                s.name.clone()
            }
        });
        modal(44., |panel| {
            panel
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" {
                        this.submit_options(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.2))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal()
                                .child(title),
                        )
                        .when_some(subtitle, |d, subtitle| {
                            d.child(
                                div()
                                    .text_size(rems(1.))
                                    .text_color(rgb(0xaabdb4))
                                    .child(subtitle),
                            )
                        }),
                )
                .child(
                    div()
                        .id("install-options")
                        .max_h(rems(22.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(rems(1.))
                        .children(current.into_iter().flat_map(|s| &s.groups).enumerate().map(
                            |(gi, group)| {
                                let pick = group.pick;
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.2))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(rems(0.6))
                                            .items_baseline()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(group.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(rems(0.95))
                                                    .text_color(rgb(0xaabdb4))
                                                    .child(pick_hint(pick)),
                                            ),
                                    )
                                    .children(group.choices.iter().enumerate().map(
                                        |(ci, choice)| {
                                            let unusable = choice.usability == Usability::NotUsable
                                                && !choice.selected;
                                            div()
                                                .id(("install-option", gi * 4096 + ci))
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.7))
                                                .px(rems(0.8))
                                                .py(rems(0.5))
                                                .rounded(rems(0.7))
                                                .when(focus == &Some((gi, ci)), |d| {
                                                    d.bg(rgba(0xffffff12))
                                                })
                                                .when(unusable, |d| d.opacity(0.45))
                                                .when(!unusable, |d| {
                                                    d.cursor_pointer()
                                                        .hover(|s| s.bg(rgba(0xffffff18)))
                                                })
                                                .child(marker(pick, choice.selected))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .whitespace_normal()
                                                        .child(choice.name.clone()),
                                                )
                                                .when_some(tag(choice.usability), |d, tag| {
                                                    d.child(
                                                        div()
                                                            .flex_none()
                                                            .text_size(rems(0.9))
                                                            .text_color(rgb(0xaabdb4))
                                                            .child(tag),
                                                    )
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(Dialog::Options {
                                                        wizard,
                                                        step,
                                                        focus,
                                                        ..
                                                    }) = &mut this.dialog
                                                    {
                                                        wizard.toggle(index, gi, ci);
                                                        *step = index;
                                                        *focus = Some((gi, ci));
                                                    }
                                                    cx.notify();
                                                }))
                                        },
                                    ))
                            },
                        )),
                )
                .when_some(
                    detail.filter(|c| !c.description.is_empty() || c.image.is_some()),
                    |d, choice| {
                        d.child(
                            div()
                                .id("install-option-detail")
                                .max_h(rems(16.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(rems(0.6))
                                .p(rems(0.8))
                                .rounded(rems(1.))
                                .bg(rgba(0xffffff0c))
                                .when_some(choice.image.clone(), |d, image| {
                                    d.child(
                                        img(image)
                                            .w_full()
                                            .max_h(rems(10.))
                                            .object_fit(ObjectFit::Contain),
                                    )
                                })
                                .when(!choice.description.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(rems(1.))
                                            .whitespace_normal()
                                            .child(choice.description.clone()),
                                    )
                                }),
                        )
                    },
                )
                .when_some(self.error.clone(), |d, error| {
                    d.child(
                        div()
                            .text_color(rgb(0xffc4ab))
                            .whitespace_normal()
                            .child(error),
                    )
                })
                .child(
                    dialog_actions()
                        .child(text_button("cancel-install-options", "Cancel").when(
                            !self.loading,
                            |d| {
                                d.on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_options(window, cx)
                                }))
                            },
                        ))
                        .when(index > 0, |d| {
                            d.child(text_button("back-install-options", "Back").when(
                                !self.loading,
                                |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.move_options_step(false, cx)
                                    }))
                                },
                            ))
                        })
                        .child(
                            text_button(
                                "submit-install-options",
                                if last { "Install" } else { "Next" },
                            )
                            .bg(rgba(0xffffff12))
                            .when(self.loading, |d| {
                                d.child(spinner("install-options-spinner", 1.2))
                            })
                            .when(!self.loading, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.submit_options(cx)))
                            }),
                        ),
                )
        })
        .into_any_element()
    }
}
