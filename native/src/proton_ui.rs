use crate::{
    Launcher,
    icons::icon,
    views::{modal, setting_switch, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::proton::{ProtonRelease, ProtonSource, RunnerOrigin};

pub(crate) struct ProtonModalState {
    pub selected_source: ProtonSource,
    pub releases: Vec<ProtonRelease>,
    pub loading: bool,
    pub error: Option<String>,
    pub return_to_game_settings: Option<String>,
    pub scroll: ScrollHandle,
}

impl ProtonModalState {
    pub(crate) fn new(return_to_game_settings: Option<String>) -> Self {
        Self {
            selected_source: ProtonSource::GeProton,
            releases: Vec::new(),
            loading: false,
            error: None,
            return_to_game_settings,
            scroll: ScrollHandle::new(),
        }
    }
}

fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(rems(0.65))
        .py(rems(0.32))
        .rounded_full()
        .cursor_pointer()
        .text_size(rems(0.9))
        .bg(if selected {
            rgba(0x9ff4bc2e)
        } else {
            rgba(0xffffff12)
        })
        .text_color(if selected {
            rgb(0x9ff4bc)
        } else {
            rgb(0xdce6e0)
        })
        .hover(|s| s.bg(rgba(0xffffff22)))
        .child(label.into())
}

impl Launcher {
    pub(crate) fn open_proton_manager(
        &mut self,
        return_to_game: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.menu = false;
        self.game_menu = None;
        self.proton_modal = Some(ProtonModalState::new(return_to_game));
        self.load_proton_releases(ProtonSource::GeProton, false, cx);
        cx.notify();
    }

    pub(crate) fn close_proton_manager(&mut self, cx: &mut Context<Self>) {
        let return_key = self
            .proton_modal
            .take()
            .and_then(|state| state.return_to_game_settings);
        self.proton_fetch_task = None;
        if let Some(key) = return_key {
            self.open_launch_settings(key, cx);
        }
        cx.notify();
    }

    pub(crate) fn load_proton_releases(
        &mut self,
        source: ProtonSource,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = &mut self.proton_modal {
            state.selected_source = source;
            state.error = None;
            if !force
                && let Some(cached) = self.backend.cached_proton_releases(source)
            {
                state.releases = cached;
                state.loading = false;
                cx.notify();
                return;
            }
            state.loading = true;
            state.releases.clear();
        }
        let backend = self.backend.clone();
        self.proton_fetch_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.fetch_proton_releases(source, force) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = &mut this.proton_modal
                    && state.selected_source == source
                {
                    state.loading = false;
                    match result {
                        Ok(releases) => {
                            state.releases = releases;
                            state.error = None;
                        }
                        Err(err) => state.error = Some(err),
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn install_proton_release(
        &mut self,
        release: ProtonRelease,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            return;
        }
        let backend = self.backend.clone();
        let version = release.version.clone();
        cx.spawn(async move |this, cx| {
            let poll_backend = backend.clone();
            let poll_this = this.clone();
            let poll = cx.spawn(async move |cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    let active = !poll_backend.active_proton_installs().is_empty();
                    let keep = poll_this
                        .update(cx, |_, cx| {
                            cx.notify();
                            active
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            });
            let result = cx
                .background_executor()
                .spawn(async move { backend.install_proton_release(&release) })
                .await;
            drop(poll);
            this.update(cx, |this, cx| {
                match result {
                    Ok(_) => this.notice(format!("Installed {version}."), cx),
                    Err(err) if err == "Cancelled" => {
                        this.notice(format!("Cancelled {version} download."), cx)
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

    pub(crate) fn remove_proton_build(&mut self, version: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let target = version.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend.remove_proton_build(&target) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.notice(format!("Removed {version}."), cx),
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn start_proton_auto_updates(&mut self, cx: &mut Context<Self>) {
        if self.host != raesir_backend::model::Os::Linux || self.closing {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.refresh_compatibility_databases();
                    backend.auto_update_latest_proton()
                })
                .await;
            if let Ok(updated) = result
                && !updated.is_empty()
            {
                this.update(cx, |this, cx| {
                    this.notice(format!("Updated Proton: {}", updated.join(", ")), cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn proton_manager_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.proton_modal else {
            return div().into_any_element();
        };
        let cfg = self.backend.proton_config();
        let installed = self.backend.installed_proton_builds();
        let active_installs = self.backend.active_proton_installs();
        let default_name = cfg.default_proton.clone();
        let selected_source = state.selected_source;

        modal(30., |panel| {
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
                                .text_size(rems(1.25))
                                .child("Wine & Proton"),
                        )
                        .child(
                            crate::header::button("close-proton-modal", "close", false).on_click(
                                cx.listener(|this, _, _, cx| this.close_proton_manager(cx)),
                            ),
                        ),
                )
                .child(
                    setting_switch(
                        "proton-auto-update-latest",
                        "Auto-update -latest builds",
                        cfg.auto_update_latest,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = !this.backend.proton_config().auto_update_latest;
                        if let Err(err) = this.backend.set_proton_auto_update_latest(next) {
                            this.notice(err, cx);
                        }
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .id("proton-modal-scroll")
                        .w_full()
                        .max_h(rems(32.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.9))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.4))
                                        .child(
                                            div()
                                                .text_size(rems(0.95))
                                                .text_color(rgb(0xaabdb4))
                                                .child(format!("Installed ({})", installed.len())),
                                        )
                                        .when(installed.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_size(rems(0.95))
                                                    .text_color(rgb(0x889990))
                                                    .child("No Proton or Wine builds detected yet."),
                                            )
                                        })
                                        .children(installed.iter().enumerate().map(|(idx, build)| {
                                            let is_default = default_name.as_deref()
                                                == Some(build.name.as_str())
                                                || default_name.as_deref()
                                                    == Some(build.id().as_str());
                                            let name_for_default = build.name.clone();
                                            let name_for_remove = build.name.clone();
                                            let subtitle = match &build.upstream_tag {
                                                Some(tag) => format!(
                                                    "{} · {} · {}",
                                                    build.origin.label(),
                                                    build.kind.label(),
                                                    tag
                                                ),
                                                None => format!(
                                                    "{} · {}",
                                                    build.origin.label(),
                                                    build.kind.label()
                                                ),
                                            };
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(rems(0.5))
                                                .px(rems(0.75))
                                                .py(rems(0.5))
                                                .rounded(rems(0.8))
                                                .bg(rgba(0xffffff0d))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .text_size(rems(1.))
                                                                .truncate()
                                                                .child(build.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(rems(0.82))
                                                                .text_color(rgb(0x9fb2a8))
                                                                .child(subtitle),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(rems(0.35))
                                                        .flex_none()
                                                        .child(
                                                            chip(
                                                                ("proton-default", idx),
                                                                if is_default {
                                                                    "Default"
                                                                } else {
                                                                    "Set default"
                                                                },
                                                                is_default,
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let next = if is_default {
                                                                        None
                                                                    } else {
                                                                        Some(
                                                                            name_for_default
                                                                                .clone(),
                                                                        )
                                                                    };
                                                                    if let Err(err) = this
                                                                        .backend
                                                                        .set_default_proton(next)
                                                                    {
                                                                        this.notice(err, cx);
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                        .when(
                                                            build.origin == RunnerOrigin::Managed,
                                                            |d| {
                                                                d.child(
                                                                    text_button(
                                                                        ("proton-remove", idx),
                                                                        "",
                                                                    )
                                                                    .px(rems(0.45))
                                                                    .py(rems(0.35))
                                                                    .child(
                                                                        icon("trash")
                                                                            .size(rems(1.0)),
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.remove_proton_build(
                                                                                name_for_remove
                                                                                    .clone(),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            },
                                                        ),
                                                )
                                        })),
                                )
                                .child(
                                    div()
                                        .pt(rems(0.6))
                                        .border_t_1()
                                        .border_color(rgba(0xffffff1a))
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
                                                        .text_size(rems(0.95))
                                                        .text_color(rgb(0xaabdb4))
                                                        .child("Download builds"),
                                                )
                                                .child(
                                                    text_button("proton-refresh", "Refresh")
                                                        .px(rems(0.6))
                                                        .py(rems(0.25))
                                                        .text_size(rems(0.88))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.load_proton_releases(
                                                                    selected_source,
                                                                    true,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(rems(0.35))
                                                .children(
                                                    ProtonSource::offered()
                                                        .into_iter()
                                                        .enumerate()
                                                        .map(|(idx, src)| {
                                                            chip(
                                                                ("proton-source", idx),
                                                                src.label(),
                                                                src == selected_source,
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.load_proton_releases(
                                                                        src, false, cx,
                                                                    );
                                                                },
                                                            ))
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(rems(0.85))
                                                .text_color(rgb(0x9fb2a8))
                                                .child(selected_source.description()),
                                        )
                                        .when(state.loading, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(0.5))
                                                    .py(rems(0.5))
                                                    .child(crate::header::spinner(
                                                        "proton-loading",
                                                        1.1,
                                                    ))
                                                    .child("Loading releases…"),
                                            )
                                        })
                                        .when_some(state.error.clone(), |d, err| {
                                            d.child(
                                                div()
                                                    .text_size(rems(0.9))
                                                    .text_color(rgb(0xffcf70))
                                                    .whitespace_normal()
                                                    .child(err),
                                            )
                                        })
                                        .children(state.releases.iter().take(12).enumerate().map(
                                            |(idx, rel)| {
                                                let active = active_installs
                                                    .iter()
                                                    .find(|j| j.version == rel.version);
                                                let is_installed = installed.iter().any(|b| {
                                                    b.origin == RunnerOrigin::Managed
                                                        && b.name == rel.version
                                                });
                                                let has_update =
                                                    self.backend.has_proton_update(rel);
                                                let rel_clone = rel.clone();
                                                let version_cancel = rel.version.clone();
                                                let meta = if rel.is_latest_channel {
                                                    format!("Tracks newest ({})", rel.tag)
                                                } else if !rel.date.is_empty() {
                                                    rel.date.clone()
                                                } else {
                                                    rel.source.label().to_owned()
                                                };
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(rems(0.5))
                                                    .px(rems(0.75))
                                                    .py(rems(0.45))
                                                    .rounded(rems(0.75))
                                                    .bg(rgba(0xffffff0a))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .flex_col()
                                                            .child(
                                                                div()
                                                                    .text_size(rems(0.96))
                                                                    .truncate()
                                                                    .child(rel.version.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(rems(0.8))
                                                                    .text_color(rgb(0x9fb2a8))
                                                                    .child(meta),
                                                            ),
                                                    )
                                                    .child(if let Some(job) = active {
                                                        chip(
                                                            ("proton-cancel", idx),
                                                            format!(
                                                                "{} Cancel",
                                                                job.progress.label()
                                                            ),
                                                            false,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.backend
                                                                    .cancel_proton_install(
                                                                        &version_cancel,
                                                                    );
                                                                cx.notify();
                                                            },
                                                        ))
                                                    } else if is_installed && !has_update {
                                                        chip(
                                                            ("proton-installed", idx),
                                                            "Installed",
                                                            true,
                                                        )
                                                    } else {
                                                        chip(
                                                            ("proton-install", idx),
                                                            if has_update {
                                                                "Update"
                                                            } else {
                                                                "Install"
                                                            },
                                                            rel.is_latest_channel,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.install_proton_release(
                                                                    rel_clone.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                    })
                                            },
                                        )),
                                ),
                        ),
                )
        })
        .into_any_element()
    }
}
