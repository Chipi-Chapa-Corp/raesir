use crate::{
    Launcher, STORES, UninstallTarget,
    header::button_tooltip,
    icons::icon,
    library::FerestreSetup,
    views::{modal, switch_pill, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::providers::ProviderId;

impl Launcher {
    pub(crate) fn open_providers(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.providers_open = true;
        cx.notify();
    }

    pub(crate) fn toggle_provider_panel(&mut self, id: ProviderId, cx: &mut Context<Self>) {
        let prefs = self.backend.provider_preferences();
        let next = !prefs.get(&id).is_none_or(|p| p.visible);
        self.backend.set_provider_visible(id, next);
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move { backend.save_ui() })
            .detach();
        if !next && self.store.is_some_and(|i| STORES[i] == id.id()) {
            self.store = None;
            self.filter(cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn choose_provider_path(&mut self, id: ProviderId, cx: &mut Context<Self>) {
        let prompt = format!("Choose {} path", id.label());
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let result = paths.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.set_provider_path(id, Some(path.to_string_lossy().into_owned()), cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.notice(error.to_string(), cx),
                    Err(error) => this.notice(error.to_string(), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn set_provider_path(
        &mut self,
        id: ProviderId,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.backend.set_provider_path(id, path);
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move { backend.save_ui() })
            .detach();
        self.sync(cx);
        cx.notify();
    }

    pub(crate) fn install_provider(&mut self, id: ProviderId, cx: &mut Context<Self>) {
        if self.closing || self.provider_task.is_some() {
            return;
        }
        match id {
            ProviderId::Xbox if raesir_backend::ferestre::setup_supported() => {
                self.configure_ferestre(FerestreSetup::Install, cx);
            }
            ProviderId::EpicV2 if raesir_backend::epic_v2::managed_install_supported() => {
                let backend = self.backend.clone();
                let task = cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.install_epic_v2() })
                        .await;
                    this.update(cx, |this, cx| {
                        this.provider_task = None;
                        match result {
                            Ok(report) => {
                                this.apply_report(report, cx);
                                this.notice("Epic Games Launcher v2 installed.".into(), cx);
                            }
                            Err(error) => this.notice(error, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                });
                self.provider_task = Some((id, "Installing…", task));
                cx.notify();
            }
            _ => {
                let url = id.install_url().to_owned();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            raesir_backend::actions::dispatch(
                                &raesir_backend::model::ActionTarget::Url { url },
                            )
                        })
                        .await;
                    if let Err(error) = result {
                        this.update(cx, |this, cx| this.notice(error, cx)).ok();
                    }
                })
                .detach();
            }
        }
    }

    pub(crate) fn uninstall_provider(&mut self, id: ProviderId, cx: &mut Context<Self>) {
        if self.closing || self.provider_task.is_some() {
            return;
        }
        match id {
            ProviderId::Xbox => self.configure_ferestre(FerestreSetup::UninstallCli, cx),
            ProviderId::EpicV2 => {
                let backend = self.backend.clone();
                let task = cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.uninstall_epic_v2() })
                        .await;
                    this.update(cx, |this, cx| {
                        this.provider_task = None;
                        match result {
                            Ok(report) => {
                                this.apply_report(report, cx);
                                this.notice("Epic Games Launcher v2 uninstalled.".into(), cx);
                            }
                            Err(error) => this.notice(error, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                });
                self.provider_task = Some((id, "Uninstalling…", task));
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn providers_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let statuses = self.backend.provider_statuses();
        let active_task = self
            .provider_task
            .as_ref()
            .map(|(id, label, _)| (*id, *label));
        let xbox_busy = self.ferestre_task.is_some();

        modal(42., |panel| {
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
                                .text_size(rems(1.3))
                                .child("Providers"),
                        )
                        .child(
                            crate::header::button("close-providers", "close", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.providers_open = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(
                    div()
                        .id("providers-list")
                        .flex()
                        .flex_col()
                        .gap(rems(0.65))
                        .max_h(rems(32.))
                        .overflow_y_scroll()
                        .children(statuses.into_iter().enumerate().map(|(idx, status)| {
                            let id = status.id;
                            let busy_label = if id == ProviderId::Xbox && xbox_busy {
                                Some("Working…")
                            } else {
                                active_task.and_then(|(task_id, label)| (task_id == id).then_some(label))
                            };
                            let busy = busy_label.is_some()
                                || (id == ProviderId::EpicV2 && active_task.is_some());
                            let state_label = if status.managed_installed {
                                "Detected · Raesir"
                            } else if status.detected {
                                "Detected"
                            } else {
                                "Not detected"
                            };
                            let path_text = status
                                .detected_path
                                .clone()
                                .or_else(|| status.custom_path.clone())
                                .unwrap_or_else(|| "No path detected".into());

                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.45))
                                .p(rems(0.85))
                                .rounded(rems(0.9))
                                .bg(rgba(0xffffff0f))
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
                                                .min_w_0()
                                                .child(icon(id.id()))
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(id.label()),
                                                )
                                                .child(
                                                    div()
                                                        .px(rems(0.5))
                                                        .py(rems(0.15))
                                                        .rounded_full()
                                                        .text_size(rems(0.9))
                                                        .bg(if status.detected {
                                                            rgba(0x9ff4bc22)
                                                        } else {
                                                            rgba(0xffffff16)
                                                        })
                                                        .text_color(if status.detected {
                                                            rgb(0x9ff4bc)
                                                        } else {
                                                            rgb(0xc8d2cd)
                                                        })
                                                        .child(state_label),
                                                ),
                                        )
                                        .child(
                                            button_tooltip(
                                                div()
                                                    .id(("provider-panel-toggle", idx))
                                                    .cursor_pointer()
                                                    .child(switch_pill(status.visible))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_provider_panel(id, cx);
                                                    })),
                                                if status.visible {
                                                    "Hide provider button from top bar"
                                                } else {
                                                    "Show provider button in top bar"
                                                },
                                            ),
                                        ),
                                )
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
                                                .text_size(rems(0.95))
                                                .text_color(rgb(0xb4c0ba))
                                                .child(path_text),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .gap(rems(0.35))
                                                .child(
                                                    text_button(
                                                        ("provider-path", idx),
                                                        "Change path",
                                                    )
                                                    .bg(rgba(0xffffff12))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.choose_provider_path(id, cx);
                                                    })),
                                                )
                                                .when(status.custom_path.is_some(), |d| {
                                                    d.child(
                                                        text_button(
                                                            ("provider-reset", idx),
                                                            "Reset",
                                                        )
                                                        .bg(rgba(0xffffff12))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.set_provider_path(
                                                                    id, None, cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                })
                                                .when(!status.detected, |d| {
                                                    let install_label =
                                                        busy_label.unwrap_or("Install");
                                                    d.child(
                                                        text_button(
                                                            ("provider-install", idx),
                                                            install_label,
                                                        )
                                                        .bg(rgba(0x9ff4bc22))
                                                        .when(!busy, |d| {
                                                            d.on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.install_provider(id, cx);
                                                                },
                                                            ))
                                                        }),
                                                    )
                                                })
                                                .when(status.managed_installed, |d| {
                                                    let uninstall_label =
                                                        busy_label.unwrap_or("Uninstall");
                                                    d.child(
                                                        text_button(
                                                            ("provider-uninstall", idx),
                                                            uninstall_label,
                                                        )
                                                        .bg(rgba(0xff8f8f22))
                                                        .when(!busy, |d| {
                                                            d.on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.confirm = Some(
                                                                        UninstallTarget::Provider(
                                                                            id,
                                                                        ),
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                        }),
                                                    )
                                                }),
                                        ),
                                )
                        })),
                )
        })
        .into_any_element()
    }
}
