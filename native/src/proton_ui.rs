use crate::{
    Launcher,
    header::button_tooltip,
    icons::icon,
    views::{modal, setting_switch},
};
use gpui::{prelude::*, *};
use raesir_backend::proton::{InstalledBuild, ProtonRelease, ProtonSource, RunnerOrigin};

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

fn source_tab_label(source: ProtonSource) -> &'static str {
    match source {
        ProtonSource::GeProton => "GE",
        ProtonSource::ProtonCachyos => "CachyOS",
        ProtonSource::UmuProton => "UMU",
        ProtonSource::DwProton => "DW",
        ProtonSource::ProtonEm => "EM",
        ProtonSource::ProtonSarek => "Sarek",
    }
}

fn installed_meta(build: &InstalledBuild) -> String {
    let mut parts = vec![build.origin.label().to_owned()];
    let lower = build.name.to_ascii_lowercase();
    let kind_label = build.kind.label();
    if !lower.contains(&kind_label.to_ascii_lowercase()) {
        parts.push(kind_label.to_owned());
    }
    if let Some(tag) = &build.upstream_tag
        && tag != &build.name
    {
        parts.push(tag.clone());
    }
    parts.join(" · ")
}

fn release_meta(rel: &ProtonRelease) -> Option<String> {
    if rel.is_latest_channel && !rel.tag.is_empty() {
        Some(rel.tag.clone())
    } else if !rel.date.is_empty() {
        Some(rel.date.clone())
    } else {
        None
    }
}

fn row_action_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(rems(0.85))
        .py(rems(0.4))
        .rounded(rems(0.65))
        .cursor_pointer()
        .bg(if primary {
            rgba(0xffffff22)
        } else {
            rgba(0xffffff16)
        })
        .text_color(rgb(0xf0f8f3))
        .hover(move |s| {
            s.bg(if primary {
                rgba(0xffffff30)
            } else {
                rgba(0xffffff24)
            })
        })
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

        let console_active = self.console_mode;
        modal(42., |panel| {
            panel
                .when(console_active, |p| {
                    p.w(relative(0.86)).max_h(relative(0.92))
                })
                .when(!console_active, |p| p.max_h(relative(0.86)))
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
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.35))
                                .child(
                                    button_tooltip(
                                        crate::header::button("proton-refresh", "sync", false),
                                        "Refresh",
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.load_proton_releases(selected_source, true, cx);
                                        },
                                    )),
                                )
                                .child(
                                    crate::console::glyphs::modal_close_button(
                                        "close-proton-modal",
                                        self.console_mode,
                                        self.gamepad_family,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_proton_manager(cx)
                                    })),
                                ),
                        ),
                )
                .child(
                    setting_switch(
                        "proton-auto-update-latest",
                        "Auto-update latest builds",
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
                        .max_h(rems(34.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.85))
                                .when(!installed.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.4))
                                            .children(installed.iter().enumerate().map(
                                                |(idx, build)| {
                                                    let is_default = default_name.as_deref()
                                                        == Some(build.name.as_str())
                                                        || default_name.as_deref()
                                                            == Some(build.id().as_str());
                                                    let name_for_default = build.name.clone();
                                                    let name_for_remove = build.name.clone();
                                                    let meta = installed_meta(build);
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(rems(0.75))
                                                        .px(rems(0.85))
                                                        .py(rems(0.55))
                                                        .rounded(rems(0.8))
                                                        .bg(rgba(0xffffff0f))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .flex()
                                                                .items_center()
                                                                .gap(rems(0.6))
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .child(build.name.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .text_color(rgb(0x9fb0a7))
                                                                        .child(meta),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(rems(0.45))
                                                                .flex_none()
                                                                .when(
                                                                    build.origin
                                                                        == RunnerOrigin::Managed,
                                                                    |d| {
                                                                        d.child(button_tooltip(
                                                                            div()
                                                                                .id((
                                                                                    "proton-remove",
                                                                                    idx,
                                                                                ))
                                                                                .size(rems(2.15))
                                                                                .rounded_full()
                                                                                .bg(rgba(
                                                                                    0xffffff14,
                                                                                ))
                                                                                .hover(|s| {
                                                                                    s.bg(rgba(
                                                                                        0xffffff24,
                                                                                    ))
                                                                                })
                                                                                .cursor_pointer()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(
                                                                                    icon("trash")
                                                                                        .size(rems(
                                                                                            1.0,
                                                                                        )),
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this, _, _, cx| {
                                                                                            this.remove_proton_build(
                                                                                                name_for_remove.clone(),
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                            "Remove",
                                                                        ))
                                                                    },
                                                                )
                                                                .child(
                                                                    row_action_button(
                                                                        ("proton-default", idx),
                                                                        if is_default {
                                                                            "Default"
                                                                        } else {
                                                                            "Set default"
                                                                        },
                                                                        is_default,
                                                                    )
                                                                    .when(is_default, |d| {
                                                                        d.font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                    })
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
                                                                                .set_default_proton(
                                                                                    next,
                                                                                )
                                                                            {
                                                                                this.notice(err, cx);
                                                                            }
                                                                            cx.notify();
                                                                        },
                                                                    )),
                                                                ),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .child(
                                    div()
                                        .when(!installed.is_empty(), |d| {
                                            d.pt(rems(0.7))
                                                .border_t_1()
                                                .border_color(rgba(0xffffff18))
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.55))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.2))
                                                .p(rems(0.22))
                                                .rounded_full()
                                                .bg(rgba(0xffffff0f))
                                                .children(
                                                    ProtonSource::offered()
                                                        .into_iter()
                                                        .enumerate()
                                                        .map(|(idx, src)| {
                                                            let active = src == selected_source;
                                                            button_tooltip(
                                                                div()
                                                                    .id(("proton-source", idx))
                                                                    .flex_1()
                                                                    .py(rems(0.4))
                                                                    .px(rems(0.4))
                                                                    .rounded_full()
                                                                    .cursor_pointer()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .bg(if active {
                                                                        rgba(0xffffff24)
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .text_color(if active {
                                                                        rgb(0xf0f8f3)
                                                                    } else {
                                                                        rgb(0xb4c0ba)
                                                                    })
                                                                    .when(active, |d| {
                                                                        d.font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                    })
                                                                    .hover(move |s| {
                                                                        s.bg(if active {
                                                                            rgba(0xffffff2c)
                                                                        } else {
                                                                            rgba(0xffffff12)
                                                                        })
                                                                        .text_color(rgb(0xf0f8f3))
                                                                    })
                                                                    .child(source_tab_label(src))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.load_proton_releases(
                                                                                src, false, cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                src.description(),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .when(state.loading, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(0.5))
                                                    .py(rems(0.6))
                                                    .text_color(rgb(0xb4c0ba))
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
                                                let meta = release_meta(rel);
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(rems(0.75))
                                                    .px(rems(0.85))
                                                    .py(rems(0.55))
                                                    .rounded(rems(0.8))
                                                    .bg(rgba(0xffffff0c))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap(rems(0.6))
                                                            .child(
                                                                div()
                                                                    .truncate()
                                                                    .font_weight(
                                                                        FontWeight::MEDIUM,
                                                                    )
                                                                    .child(rel.version.clone()),
                                                            )
                                                            .when_some(meta, |d, meta| {
                                                                d.child(
                                                                    div()
                                                                        .flex_none()
                                                                        .text_color(rgb(0x9fb0a7))
                                                                        .child(meta),
                                                                )
                                                            }),
                                                    )
                                                    .child(if let Some(job) = active {
                                                        row_action_button(
                                                            ("proton-cancel", idx),
                                                            format!(
                                                                "{} · Cancel",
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
                                                        .into_any_element()
                                                    } else if is_installed && !has_update {
                                                        div()
                                                            .flex_none()
                                                            .px(rems(0.6))
                                                            .text_color(rgb(0x9fb0a7))
                                                            .child("Installed")
                                                            .into_any_element()
                                                    } else {
                                                        row_action_button(
                                                            ("proton-install", idx),
                                                            if has_update {
                                                                "Update"
                                                            } else {
                                                                "Install"
                                                            },
                                                            true,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.install_proton_release(
                                                                    rel_clone.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .into_any_element()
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

#[cfg(test)]
mod tests {
    use super::{installed_meta, release_meta, source_tab_label};
    use raesir_backend::proton::{
        InstalledBuild, ProtonRelease, ProtonSource, RunnerKind, RunnerOrigin,
    };
    use std::path::PathBuf;

    #[test]
    fn installed_meta_skips_redundant_kind_and_same_tag() {
        let steam = InstalledBuild {
            name: "Proton - Experimental".into(),
            kind: RunnerKind::Proton,
            origin: RunnerOrigin::Steam,
            root: PathBuf::from("/tmp/proton"),
            bin: PathBuf::from("/tmp/proton/proton"),
            is_latest_channel: false,
            upstream_tag: None,
        };
        assert_eq!(installed_meta(&steam), "Steam");

        let custom = InstalledBuild {
            name: "GE-Proton-latest".into(),
            kind: RunnerKind::Proton,
            origin: RunnerOrigin::Managed,
            root: PathBuf::from("/tmp/ge"),
            bin: PathBuf::from("/tmp/ge/proton"),
            is_latest_channel: true,
            upstream_tag: Some("GE-Proton11-17".into()),
        };
        assert_eq!(installed_meta(&custom), "Raesir · GE-Proton11-17");

        let wine = InstalledBuild {
            name: "System 9.0".into(),
            kind: RunnerKind::Wine,
            origin: RunnerOrigin::System,
            root: PathBuf::from("/usr"),
            bin: PathBuf::from("/usr/bin/wine"),
            is_latest_channel: false,
            upstream_tag: None,
        };
        assert_eq!(installed_meta(&wine), "System · Wine");
    }

    #[test]
    fn release_meta_is_concise() {
        let latest = ProtonRelease {
            source: ProtonSource::GeProton,
            version: "GE-Proton-latest".into(),
            tag: "GE-Proton11-17".into(),
            download_url: String::new(),
            size_bytes: 0,
            checksum_url: None,
            release_url: String::new(),
            date: "2026-12-06".into(),
            is_latest_channel: true,
        };
        assert_eq!(release_meta(&latest).as_deref(), Some("GE-Proton11-17"));

        let dated = ProtonRelease {
            is_latest_channel: false,
            ..latest
        };
        assert_eq!(release_meta(&dated).as_deref(), Some("2026-12-06"));
    }

    #[test]
    fn source_tabs_drop_repeated_proton_prefix() {
        for src in ProtonSource::offered() {
            assert!(!source_tab_label(src).contains("Proton"));
        }
    }
}
