use crate::{
    Launcher, UninstallTarget,
    header::button_tooltip,
    icons::icon,
    library::FerestreSetup,
    views::{modal, switch_pill, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::providers::ProviderId;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderAction {
    Install,
    Uninstall,
    SignIn,
    SignOut,
}

impl ProviderAction {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Install => "Installing…",
            Self::Uninstall => "Uninstalling…",
            Self::SignIn => "Signing in…",
            Self::SignOut => "Signing out…",
        }
    }
}

impl Launcher {
    pub(crate) fn open_providers(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.providers_open = true;
        cx.notify();
    }

    pub(crate) fn toggle_provider_panel(&mut self, id: ProviderId, cx: &mut Context<Self>) {
        let current = self
            .backend
            .provider_statuses()
            .into_iter()
            .find(|s| s.id == id)
            .is_some_and(|s| s.visible);
        let next = !current;
        self.backend.set_provider_visible(id, next);
        let backend = self.backend.clone();
        cx.background_executor()
            .spawn(async move { backend.save_ui() })
            .detach();
        let visible_stores = self.backend.visible_stores();
        if self
            .store
            .is_some_and(|i| visible_stores.len() <= 1 || !visible_stores.contains(&i))
        {
            self.store = None;
            self.store_search_key = None;
            self.filter(cx);
        } else if self.in_store_mode() {
            self.store_search_key = None;
            self.trigger_store_search(0, cx);
            cx.notify();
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
                                this.refresh_store_search_if_active(cx);
                                this.notice("Epic Games Launcher v2 installed.".into(), cx);
                            }
                            Err(error) => this.notice(error, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                });
                self.provider_task = Some((id, ProviderAction::Install, task));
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

    pub(crate) fn sign_in_epic_v2(
        &mut self,
        retry_download: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.provider_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sign_in_epic_v2() })
                .await;
            this.update(cx, |this, cx| {
                this.provider_task = None;
                match result {
                    Ok((true, report)) => {
                        if let Some(report) = report {
                            this.apply_report(report, cx);
                            this.refresh_store_search_if_active(cx);
                        }
                        if let Some(key) = retry_download {
                            this.control_download(key, true, cx);
                        } else {
                            this.notice("Signed in to Epic Games Launcher v2.".into(), cx);
                        }
                    }
                    Ok((false, _)) => {
                        this.notice("Epic Games Launcher v2 sign-in was closed.".into(), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.provider_task = Some((ProviderId::EpicV2, ProviderAction::SignIn, task));
        cx.notify();
    }

    pub(crate) fn sign_out_epic_v2(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.provider_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sign_out_epic_v2() })
                .await;
            this.update(cx, |this, cx| {
                this.provider_task = None;
                match result {
                    Ok(report) => {
                        this.apply_report(report, cx);
                        this.refresh_store_search_if_active(cx);
                        this.notice("Signed out of Epic Games Launcher v2.".into(), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.provider_task = Some((ProviderId::EpicV2, ProviderAction::SignOut, task));
        cx.notify();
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
                                this.refresh_store_search_if_active(cx);
                                this.notice("Epic Games Launcher v2 uninstalled.".into(), cx);
                            }
                            Err(error) => this.notice(error, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                });
                self.provider_task = Some((id, ProviderAction::Uninstall, task));
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn providers_action_count(&self) -> usize {
        self.backend.provider_statuses().len() * 2
    }

    pub(crate) fn activate_provider_action(&mut self, index: usize, cx: &mut Context<Self>) {
        let statuses = self.backend.provider_statuses();
        let provider_idx = index / 2;
        let is_secondary = index % 2 == 1;
        let Some(status) = statuses.get(provider_idx) else {
            return;
        };
        let id = status.id;
        if !is_secondary {
            self.toggle_provider_panel(id, cx);
            return;
        }
        if id == ProviderId::Xbox {
            if !status.detected && status.managed_installable {
                self.configure_ferestre(FerestreSetup::Install, cx);
            } else if status.detected && status.signed_in == Some(false) {
                self.configure_ferestre(FerestreSetup::SignIn, cx);
            } else if status.detected && status.signed_in == Some(true) {
                self.configure_ferestre(FerestreSetup::SignOut, cx);
            } else {
                self.choose_provider_path(id, cx);
            }
        } else if id == ProviderId::EpicV2 {
            if !status.detected && status.managed_installable {
                self.install_provider(id, cx);
            } else if status.detected && status.signed_in == Some(false) {
                self.sign_in_epic_v2(None, cx);
            } else if status.detected && status.signed_in == Some(true) {
                self.sign_out_epic_v2(cx);
            } else {
                self.choose_provider_path(id, cx);
            }
        } else if !status.detected && status.managed_installable {
            self.install_provider(id, cx);
        } else {
            self.choose_provider_path(id, cx);
        }
    }

    pub(crate) fn providers_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let focused_action = self.desktop_pad.focused_providers();
        let statuses = self.backend.provider_statuses();
        let active_task = self
            .provider_task
            .as_ref()
            .map(|(id, action, _)| (*id, *action));
        let xbox_action = self.ferestre_task.as_ref().map(|(action, _)| *action);
        let xbox_runtime_busy = self
            .download_operations
            .get(raesir_backend::ferestre::RUNTIME_JOB)
            .is_some_and(|progress| progress.active());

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
                        .w_full()
                        .max_h(rems(32.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.providers_scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.65))
                                .children(statuses.into_iter().enumerate().map(|(idx, status)| {
                            let id = status.id;
                            let row_action = if id == ProviderId::Xbox {
                                xbox_action.map(|action| match action {
                                    FerestreSetup::SignIn => ProviderAction::SignIn,
                                    FerestreSetup::SignOut => ProviderAction::SignOut,
                                    FerestreSetup::UninstallCli => ProviderAction::Uninstall,
                                    _ => ProviderAction::Install,
                                })
                            } else {
                                active_task.and_then(|(task_id, action)| {
                                    (task_id == id).then_some(action)
                                })
                            };
                            let busy = row_action.is_some()
                                || (id == ProviderId::EpicV2 && active_task.is_some());
                            let state_label = match (status.detected, status.managed_installed) {
                                (true, true) => "Installed via Raesir",
                                (true, false) => "Detected",
                                (false, _) => "Not detected",
                            };
                            let can_sign_in = status.detected
                                && matches!(id, ProviderId::EpicV2 | ProviderId::Xbox);
                            let path_detected =
                                status.detected_path.is_some() || status.custom_path.is_some();
                            let path_text = status
                                .detected_path
                                .clone()
                                .or_else(|| status.custom_path.clone())
                                .unwrap_or_else(|| "No path detected".into());

                            let row_focused = focused_action.is_some_and(|f| f / 2 == idx);
                            let secondary_focused = focused_action == Some(idx * 2 + 1);
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap(rems(0.45))
                                .p(rems(0.85))
                                .rounded(rems(0.9))
                                .bg(rgba(0xffffff0f))
                                .when(row_focused, |d| {
                                    d.border_1()
                                        .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                        .when(secondary_focused, |d| {
                                            d.bg(rgba(crate::console::glyphs::FOCUS_BG))
                                        })
                                })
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
                                                        if path_detected {
                                                            "Change path"
                                                        } else {
                                                            "Set path"
                                                        },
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
                                                .when(can_sign_in, |d| {
                                                    let signed_in = status.signed_in == Some(true);
                                                    let button_label = if row_action
                                                        == Some(ProviderAction::SignIn)
                                                    {
                                                        ProviderAction::SignIn.label()
                                                    } else if row_action
                                                        == Some(ProviderAction::SignOut)
                                                    {
                                                        ProviderAction::SignOut.label()
                                                    } else if signed_in {
                                                        "Sign out"
                                                    } else {
                                                        "Sign in"
                                                    };
                                                    let button_id = if signed_in {
                                                        ("provider-sign-out", idx)
                                                    } else {
                                                        ("provider-sign-in", idx)
                                                    };
                                                    d.child(
                                                        text_button(button_id, button_label)
                                                            .bg(if signed_in {
                                                                rgba(0xff8f8f22)
                                                            } else {
                                                                rgba(0x9ff4bc22)
                                                            })
                                                            .when(!busy, |d| {
                                                                d.on_click(cx.listener(
                                                                    move |this, _, _, cx| match (
                                                                        id, signed_in,
                                                                    ) {
                                                                        (
                                                                            ProviderId::EpicV2,
                                                                            true,
                                                                        ) => {
                                                                            this.sign_out_epic_v2(
                                                                                cx,
                                                                            );
                                                                        }
                                                                        (
                                                                            ProviderId::EpicV2,
                                                                            false,
                                                                        ) => {
                                                                            this.sign_in_epic_v2(
                                                                                None, cx,
                                                                            );
                                                                        }
                                                                        (
                                                                            ProviderId::Xbox,
                                                                            true,
                                                                        ) => {
                                                                            this.configure_ferestre(
                                                                                FerestreSetup::SignOut,
                                                                                cx,
                                                                            );
                                                                        }
                                                                        (
                                                                            ProviderId::Xbox,
                                                                            false,
                                                                        ) => {
                                                                            this.configure_ferestre(
                                                                                FerestreSetup::SignIn,
                                                                                cx,
                                                                            );
                                                                        }
                                                                        _ => {}
                                                                    },
                                                                ))
                                                            }),
                                                    )
                                                })
                                                .when(!status.detected, |d| {
                                                    let install_label = if row_action
                                                        == Some(ProviderAction::Install)
                                                    {
                                                        ProviderAction::Install.label()
                                                    } else {
                                                        "Install"
                                                    };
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
                                                    let uninstall_label = if row_action
                                                        == Some(ProviderAction::Uninstall)
                                                    {
                                                        ProviderAction::Uninstall.label()
                                                    } else {
                                                        "Uninstall"
                                                    };
                                                    d.child(
                                                        text_button(
                                                            ("provider-uninstall", idx),
                                                            uninstall_label,
                                                        )
                                                        .bg(rgba(0xff6b6b33))
                                                        .text_color(rgb(0xffb4b4))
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
                                    .when(
                                        id == ProviderId::Xbox && status.managed_installed,
                                        |d| {
                                            let cli_available =
                                                xbox_action.is_none() && !xbox_runtime_busy;
                                            let cli_label = match xbox_action {
                                                Some(FerestreSetup::UpdateCli) => "Checking CLI…",
                                                Some(FerestreSetup::MaintainCli) => "Working…",
                                                _ => "Update or repair CLI",
                                            };
                                            let runtime_label = if xbox_runtime_busy
                                                || xbox_action
                                                    == Some(FerestreSetup::MaintainRuntime)
                                            {
                                                "Updating runtime…"
                                            } else {
                                                "Update or repair runtime"
                                            };
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_end()
                                                    .gap(rems(0.35))
                                                    .child(
                                                        text_button(
                                                            "provider-xbox-cli-maintain",
                                                            cli_label,
                                                        )
                                                        .bg(rgba(0xffffff12))
                                                        .when(cli_available, |d| {
                                                            d.on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.configure_ferestre(
                                                                        FerestreSetup::MaintainCli,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                        }),
                                                    )
                                                    .child(
                                                        text_button(
                                                            "provider-xbox-runtime-maintain",
                                                            runtime_label,
                                                        )
                                                        .bg(rgba(0xffffff12))
                                                        .when(cli_available, |d| {
                                                            d.on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.configure_ferestre(
                                                                        FerestreSetup::MaintainRuntime,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                        }),
                                                    ),
                                            )
                                        },
                                    )
                            })),
                        ),
                )
        })
        .into_any_element()
    }
}
