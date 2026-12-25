use crate::{
    Launcher, UninstallTarget,
    backend::{PartitionChoice, rememberable_partition},
    header::pill,
    library::FerestreSetup,
    theme,
};
use raesir_backend::model::{Os, Volume};
use gpui::{prelude::*, *};

mod card;
mod tilt;
pub(crate) use card::{ArtworkCard, CardGrid};
pub(crate) use tilt::CardTilt;

const BANNER_GAP: f32 = 1.;

pub(crate) fn empty_state(
    title: &'static str,
    hint: Option<&'static str>,
    indicator: Option<AnyElement>,
) -> Div {
    div().flex().items_center().justify_center().child(
        theme::ink_panel()
            .flex()
            .flex_col()
            .items_center()
            .rounded(rems(1.5))
            .px(rems(2.6))
            .py(rems(2.2))
            .gap(rems(0.85))
            .child(indicator.unwrap_or_else(|| {
                crate::icons::icon("empty-search")
                    .size(rems(2.))
                    .text_color(rgb(theme::TEXT_DIM))
                    .into_any_element()
            }))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_HI))
                    .child(title),
            )
            .when_some(hint, |d, hint| {
                d.child(
                    div()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .text_color(rgb(theme::TEXT_DIM))
                        .child(hint),
                )
            }),
    )
}

pub(crate) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button_base(id, label)
        .rounded(rems(0.7))
        .text_color(rgb(theme::TEXT_PRIMARY))
        .hover(|s| s.bg(rgba(theme::HOVER_WASH)).text_color(rgb(theme::TEXT_HI)))
}

pub(crate) fn text_button_base(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .min_h(rems(2.65))
        .flex()
        .items_center()
        .gap(rems(0.5))
        .px(rems(1.))
        .py(rems(0.55))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn input_container() -> Div {
    div()
        .min_h(rems(2.65))
        .flex()
        .items_center()
        .px(rems(0.85))
        .py(rems(0.5))
        .rounded(rems(0.7))
        .bg(rgba(0x00000044))
        .border_b_1()
        .border_color(rgba(theme::INPUT_UNDERLINE))
}

pub(crate) fn choice_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(rems(0.85))
        .py(rems(0.38))
        .rounded_full()
        .cursor_pointer()
        .bg(if selected {
            rgba(0xffffff28)
        } else {
            rgba(theme::INK_ELEVATED)
        })
        .text_color(if selected {
            rgb(theme::TEXT_HI)
        } else {
            rgb(theme::TEXT_MID)
        })
        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
        .hover(move |s| {
            s.bg(if selected {
                rgba(0xffffff34)
            } else {
                rgba(0xffffff22)
            })
            .text_color(rgb(theme::TEXT_HI))
        })
        .child(label.into())
}

pub(crate) fn pill_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button_base(id, label)
        .rounded_full()
        .bg(rgba(theme::BAR_BG))
        .text_color(rgb(theme::TEXT_PRIMARY))
        .shadow(theme::dock_shadow())
        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)).text_color(rgb(theme::TEXT_HI)))
}

pub(crate) fn action_banner(message: impl Into<SharedString>) -> Div {
    theme::ink_panel()
        .w_full()
        .flex()
        .items_center()
        .rounded(rems(1.1))
        .px(rems(1.1))
        .py(rems(0.75))
        .gap(rems(0.85))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .child(message.into()),
        )
}

pub(crate) fn banner_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    text_button_base(id, label)
        .rounded_full()
        .bg(rgba(theme::ACCENT_SOFT))
        .text_color(rgb(theme::ACCENT))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(rgba(theme::ACCENT_HOVER)).text_color(rgb(theme::ACCENT_HI)))
        .flex_none()
}

pub(crate) fn modal(width: f32, content: impl FnOnce(Div) -> Div) -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(theme::SCRIM))
        .flex()
        .items_center()
        .justify_center()
        .child(content(
            theme::ink_panel()
                .relative()
                .flex()
                .flex_col()
                .items_stretch()
                .gap(rems(1.1))
                .w(rems(width))
                .max_w(relative(0.95))
                .rounded(rems(1.5))
                .p(rems(1.85)),
        ))
}

pub(crate) fn dialog_actions() -> Div {
    div().flex().justify_end().gap(rems(0.55))
}

pub(crate) fn switch_pill(enabled: bool) -> Div {
    theme::filament_switch(enabled, false)
}

pub(crate) fn setting_switch(id: &'static str, label: &'static str, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap(rems(1.))
        .py(rems(0.6))
        .cursor_pointer()
        .child(div().flex_1().min_w_0().whitespace_normal().child(label))
        .child(switch_pill(enabled))
}

impl Launcher {
    pub fn banners(&self, cx: &mut Context<Self>) -> Div {
        let scope = self.library_scope();
        let store = self.store.map(|s| crate::STORES[s]);
        let runtime_progress = self
            .download_operations
            .get(raesir_backend::ferestre::RUNTIME_JOB);
        let mut ferestre_setup = self
            .report
            .as_ref()
            .and_then(|report| crate::library::ferestre_setup(report, scope, store));
        if self.host == Os::Linux && store == Some("xbox") && scope != 2 {
            if let Some((action, _)) = &self.ferestre_task && action.changes_cli() {
                ferestre_setup = Some(*action);
            } else if self.ferestre_task.as_ref().is_some_and(|(action, _)| *action == FerestreSetup::MaintainRuntime)
                || runtime_progress.is_some_and(|state| {
                    state.operation == raesir_backend::steam_control::Operation::Update
                        && (state.active() || state.phase == raesir_backend::steam_control::Phase::Failed)
                })
            {
                ferestre_setup = Some(FerestreSetup::MaintainRuntime);
            }
        }
        let xbox_link_needed = self.report.as_ref().is_some_and(|report| {
            report.linux_systems.iter().any(|system| {
                system.root == "/" && (system.managed_ferestre || system.ferestre_client) && !system.ferestre_library
            })
        });
        let xbox_notice = ferestre_setup != Some(FerestreSetup::Install)
            && self
                .report
                .as_ref()
                .is_some_and(|report| crate::library::xbox_runtime_notice(report, scope, store));
        let partition_choices = self.backend.partition_choices();
        let mount_failures = self.backend.partition_mount_failures();
        let compact_mount_banners = self.header_state.viewport < self.zoom * 40.;
        let volumes: Vec<_> = self
            .report
            .as_ref()
            .map(|r| {
                r.volumes
                    .iter()
                    .filter(|v| {
                        !v.is_mounted()
                            && ["ntfs", "ext4", "btrfs", "linux"]
                                .contains(&v.filesystem.to_lowercase().as_str())
                            && !self.ignored_partitions.contains(&v.id)
                            && match partition_choices.get(&v.id) {
                                Some(PartitionChoice::Ignore) => false,
                                Some(PartitionChoice::Mount) => {
                                    !self.syncing && mount_failures.contains_key(&v.id)
                                }
                                None => true,
                            }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let epic_v2_status = (store == Some("epic_v2") && scope != 2).then(|| {
            self.backend
                .provider_statuses()
                .into_iter()
                .find(|s| s.id == raesir_backend::providers::ProviderId::EpicV2)
        }).flatten();
        let epic_v2_banner = epic_v2_status.and_then(|status| {
            let busy = self
                .provider_task
                .as_ref()
                .filter(|(id, _, _)| *id == raesir_backend::providers::ProviderId::EpicV2)
                .map(|(_, action, _)| action.label());
            if !status.detected && status.managed_installable {
                Some((
                    false,
                    if busy.is_some() {
                        "Downloading and installing Epic Games Launcher v2…"
                    } else {
                        "Install Epic Games Launcher v2 to browse, download, and play Epic v2 games."
                    },
                    busy.unwrap_or("Install Epic v2"),
                    busy.is_some(),
                ))
            } else if status.detected && status.signed_in == Some(false) {
                Some((
                    true,
                    if busy.is_some() {
                        "Complete Epic sign-in in your browser."
                    } else {
                        "Sign in to Epic Games v2 to load your library and download games."
                    },
                    busy.unwrap_or("Sign in to Epic v2"),
                    busy.is_some(),
                ))
            } else {
                None
            }
        });
        let app_update = self.app_update.clone();
        let diagnostic_banner = self.diagnostic_banner_element(cx);
        let focused_banner = self.desktop_pad.focused_banner();
        let mut banner_slot = 0usize;
        let mut next_banner_focused = || {
            let hit = focused_banner == Some(banner_slot);
            banner_slot += 1;
            hit
        };
        let ring = |d: Stateful<Div>, hit: bool| {
            d.when(hit, |d| {
                d.border_1()
                    .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                    .bg(rgba(crate::console::glyphs::FOCUS_BG))
            })
        };
        div()
            .w_full()
            .pt(rems(
                self.header_state.bottom()
                    + BANNER_GAP
                    + if self.console_mode { 0.55 } else { 0. },
            ))
            .px(rems(1.5))
            .pb(rems(if volumes.is_empty() && !xbox_notice && ferestre_setup.is_none() && epic_v2_banner.is_none() && app_update.is_none() && diagnostic_banner.is_none() { 0. } else { BANNER_GAP }))
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .when_some(diagnostic_banner, |d, banner| d.child(banner))
            .when_some(app_update, |d, state| {
                let version = state.release().version.clone();
                let busy = state.busy();
                let message = match &state {
                    crate::app_shell::AppUpdateState::Available(_) => {
                        format!("Raesir {version} is available")
                    }
                    crate::app_shell::AppUpdateState::Downloading { percent, .. } => match percent {
                        Some(pct) => format!("Downloading Raesir {version}… {pct}%"),
                        None => format!("Downloading Raesir {version}…"),
                    },
                    crate::app_shell::AppUpdateState::Installing(_) => {
                        format!("Installing Raesir {version}…")
                    }
                };
                d.child(
                    action_banner(message)
                        .when(!busy, |d| {
                            d.child(
                                banner_button("update-and-restart", "Update & restart").on_click(
                                    cx.listener(|this, _, _, cx| this.start_app_update(cx)),
                                ),
                            )
                            .child(banner_button("dismiss-app-update", "Dismiss").on_click(
                                cx.listener(|this, _, _, cx| this.dismiss_app_update(cx)),
                            ))
                        })
                        .when(
                            matches!(state, crate::app_shell::AppUpdateState::Downloading { .. }),
                            |d| {
                                d.child(banner_button("cancel-app-update", "Cancel").on_click(
                                    cx.listener(|this, _, _, cx| this.cancel_app_update(cx)),
                                ))
                            },
                        ),
                )
            })
            .when_some(epic_v2_banner, |d, (is_sign_in, message, label, busy)| {
                let hit = !busy && next_banner_focused();
                d.child(
                    action_banner(message).child(
                        ring(banner_button("configure-epic-v2", label), hit).when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                if is_sign_in {
                                    this.sign_in_epic_v2(None, cx);
                                } else {
                                    this.install_provider(
                                        raesir_backend::providers::ProviderId::EpicV2,
                                        cx,
                                    );
                                }
                            }))
                        }),
                    ),
                )
            })
            .when_some(ferestre_setup, |d, setup| {
                let action = self.ferestre_task.as_ref().map(|(action, _)| *action);
                let busy = action == Some(setup);
                let runtime_setup = matches!(setup, FerestreSetup::Runtime | FerestreSetup::MaintainRuntime);
                let runtime_active = runtime_setup
                    && runtime_progress.is_some_and(|state| state.active());
                let (message, label) = match (setup, busy) {
                    (FerestreSetup::Install, false) => ("Install support for compatible Xbox PC games on Linux.", "Set up Xbox"),
                    (FerestreSetup::Install, true) => ("Downloading and verifying Xbox support…", "Installing…"),
                    (FerestreSetup::SignIn, false) => ("Sign in with the Microsoft account you use for Xbox PC games.", "Sign in to Xbox"),
                    (FerestreSetup::SignIn, true) => ("Complete Microsoft sign-in in the account window.", "Signing in…"),
                    (FerestreSetup::Runtime, false) => ("Install the runtime to play compatible Xbox PC games.", "Install Xbox runtime"),
                    (FerestreSetup::Runtime, true) => ("Starting the Xbox runtime install…", "Starting…"),
                    (FerestreSetup::MaintainRuntime, false) => ("Update or repair the Xbox runtime.", "Update or repair"),
                    (FerestreSetup::MaintainRuntime, true) => ("Checking the Xbox runtime release…", "Checking…"),
                    (FerestreSetup::MaintainCli | FerestreSetup::UpdateCli, _) => ("Checking the Xbox CLI release…", "Checking…"),
                    (FerestreSetup::UninstallCli, _) => ("Uninstalling the Xbox CLI…", "Uninstalling…"),
                    (FerestreSetup::SignOut, _) => ("Signing out of Xbox…", "Signing out…"),
                };
                let (message, label) = if let Some(state) = runtime_progress
                    .filter(|state| runtime_setup && !busy
                        && (state.active() || state.phase == raesir_backend::steam_control::Phase::Failed))
                {
                    (state.label(), if state.active() { "Installing…" } else { "Retry runtime install" })
                } else {
                    (message.to_owned(), label)
                };
                let primary_hit = action.is_none() && !runtime_active && next_banner_focused();
                let signin_hit = runtime_setup && xbox_link_needed && action.is_none() && next_banner_focused();
                let nexus_hit = setup == FerestreSetup::Install && !busy && next_banner_focused();
                d.child(
                    action_banner(message)
                        .child(ring(banner_button("configure-ferestre", label), primary_hit)
                            .when(action.is_none() && !runtime_active, |d| d.on_click(cx.listener(move |this, _, _, cx| this.configure_ferestre(setup, cx)))))
                        .when(runtime_setup && xbox_link_needed, |d| d.child(
                            ring(banner_button("xbox-sign-in-during-runtime",
                                if action == Some(FerestreSetup::SignIn) { "Signing in…" } else { "Sign in to Xbox" }), signin_hit)
                                .when(action.is_none(), |d| d.on_click(cx.listener(|this, _, _, cx| {
                                    this.configure_ferestre(FerestreSetup::SignIn, cx);
                                })))))
                        .when(setup == FerestreSetup::Install && !busy, |d| d.child(ring(banner_button("nexus-alternative", "Xodus Nexus").flex_none(), nexus_hit)
                            .on_click(cx.listener(|this, _, _, cx| this.support_project("nexus", cx)))))
                )
            })
            .when(xbox_notice, |d| {
                let ferestre_hit = next_banner_focused();
                let nexus_hit = next_banner_focused();
                d.child(
                    pill().w_full().rounded(rems(1.4)).px(rems(1.)).py(rems(0.7)).gap(rems(0.8))
                        .child(crate::icons::icon("warning").flex_none().text_color(rgb(0xffcf70)))
                        .child(div().flex_1().min_w_0().whitespace_normal().child("One of your Linux installations is missing Ferestre or Xodus Nexus to run Xbox games."))
                        .child(div().flex().gap(rems(0.5)).flex_none().children(
                            [("ferestre", "Ferestre", ferestre_hit), ("nexus", "Xodus Nexus", nexus_hit)].into_iter().map(|(project, label, hit)| {
                                ring(text_button(project, label).rounded_full().bg(rgba(0xffffff12)), hit)
                                    .on_click(cx.listener(move |this, _, _, cx| this.support_project(project, cx)))
                            })
                        ))
                )
            })
            .children(volumes.into_iter().map(|volume| {
                let id = volume.id.clone();
                let ntfs = volume.filesystem.eq_ignore_ascii_case("ntfs");
                let os = if volume.os == Os::Windows || ntfs {
                    "windows"
                } else {
                    "linux"
                };
                let can_mount = self.host == Os::Linux
                    && raesir_backend::mount::mount_options(&volume.filesystem).is_some();
                let busy = (self.host == Os::Linux && self.syncing) || self.closing;
                let rem_hit = self.host == Os::Linux && !busy && rememberable_partition(&id) && next_banner_focused();
                let dis_hit = self.host == Os::Linux && !busy && next_banner_focused();
                let mnt_hit = self.host == Os::Linux && !busy && can_mount && next_banner_focused();
                let (title, metadata) = volume_banner_text(volume, can_mount);
                let failure = mount_failures.get(&id).cloned()
                    .filter(|_| partition_choices.get(&id) == Some(&PartitionChoice::Mount));
                pill()
                    .rounded(rems(1.))
                    .px(rems(1.))
                    .py(rems(0.4))
                    .gap(rems(0.8))
                    .when(compact_mount_banners, |d| d.flex_col().items_stretch().gap(rems(0.15)))
                    .child(
                        div().flex().flex_1().min_w_0().items_center().gap(rems(0.8))
                            .child(crate::icons::system_icon(os).size(rems(1.55)))
                            .child(div().min_w_0().flex().flex_col().gap(rems(0.15)).py(rems(0.35))
                                .child(div().text_size(rems(1.125)).child(title))
                                .when_some(metadata, |d, text| d.child(
                                    div().text_color(rgb(0xb2c7bc)).whitespace_normal().child(text)
                                ))
                                .when_some(failure, |d, error| d.child(
                                    div().id(format!("mount-failure-{}", volume.device))
                                        .text_color(rgb(0xffcf70))
                                        .aria_description(error.clone())
                                        .child("Automatic mount failed")
                                        .tooltip(move |_, cx| {
                                            cx.new(|_| crate::header::Tooltip(error.clone())).into()
                                        })
                                ))),
                    )
                    .when(self.host == Os::Linux, |d| {
                        d.child(self.partition_actions(&id, &volume.device, can_mount, [rem_hit, dis_hit, mnt_hit], cx).when(compact_mount_banners, |actions| {
                            actions.flex_wrap().justify_end()
                        }))
                    })
            }))
    }

    fn partition_actions(
        &self,
        id: &str,
        device: &str,
        can_mount: bool,
        focused: [bool; 3],
        cx: &mut Context<Self>,
    ) -> Div {
        let checked = self.remember_partition(id);
        let busy = (self.host == Os::Linux && self.syncing) || self.closing;
        let can_remember = rememberable_partition(id);
        let remember_id = id.to_owned();
        let ignore_id = id.to_owned();
        let mount_id = id.to_owned();
        let remember = div()
            .id(format!("remember-{device}"))
            .role(Role::CheckBox)
            .aria_toggled(Toggled::from(checked))
            .aria_disabled(busy || !can_remember)
            .flex()
            .items_center()
            .gap(rems(0.5))
            .px(rems(0.65))
            .py(rems(0.6))
            .rounded(rems(0.7))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(rems(1.1))
                    .rounded(rems(0.25))
                    .border_1()
                    .border_color(rgba(0xffffff80))
                    .when(checked, |d| {
                        d.bg(rgb(0x9ff4bc)).border_color(rgb(0x9ff4bc)).child(
                            crate::icons::icon("check")
                                .size(rems(0.9))
                                .text_color(rgb(0x20342a)),
                        )
                    }),
            )
            .child("Remember")
            .when(!can_remember, |d| {
                d.opacity(0.55).tooltip(|_, cx| {
                    cx.new(|_| {
                        crate::header::Tooltip("This partition has no persistent ID".into())
                    })
                    .into()
                })
            })
            .when(!busy && can_remember, |d| {
                d.tab_index(0)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff18)))
                    .focus_visible(|s| s.bg(rgba(0xffffff28)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let checked = this.remember_partition(&remember_id);
                        this.remember_partitions
                            .insert(remember_id.clone(), !checked);
                        cx.notify();
                    }))
            });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rems(0.45))
            .when(busy, |d| d.opacity(0.55))
            .child(remember.when(focused[0], |d| {
                d.border_1()
                    .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                    .bg(rgba(crate::console::glyphs::FOCUS_BG))
            }))
            .child(
                text_button(format!("ignore-{device}"), "Dismiss")
                    .role(Role::Button)
                    .aria_disabled(busy)
                    .when(focused[1], |d| {
                        d.border_1()
                            .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                            .bg(rgba(crate::console::glyphs::FOCUS_BG))
                    })
                    .when(busy, |d| d.cursor_default())
                    .when(!busy, |d| {
                        d.tab_index(0)
                            .focus_visible(|s| s.bg(rgba(0xffffff28)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ignore_partition(ignore_id.clone(), cx);
                            }))
                    }),
            )
            .when(can_mount, |d| {
                d.child(
                    text_button(format!("mount-{device}"), "Mount")
                        .role(Role::Button)
                        .aria_label("Mount read-only")
                        .when(focused[2], |d| {
                            d.border_1()
                                .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                .bg(rgba(crate::console::glyphs::FOCUS_BG))
                        })
                        .tooltip(|_, cx| {
                            cx.new(|_| crate::header::Tooltip("Mount read-only".into()))
                                .into()
                        })
                        .aria_disabled(busy)
                        .when(busy, |d| d.cursor_default())
                        .when(!busy, |d| {
                            d.tab_index(0)
                                .focus_visible(|s| s.bg(rgba(0xffffff28)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mount(mount_id.clone(), cx);
                                }))
                        }),
                )
            })
    }

    pub(crate) fn game_menu_actions(&self, key: &str) -> Vec<(&'static str, &'static str)> {
        let Some(game) = self.games.iter().find(|g| g.source.key == key) else {
            return Vec::new();
        };
        let busy = self
            .download_operations
            .get(key)
            .is_some_and(|p| p.phase != raesir_backend::steam_control::Phase::Failed);
        let transferring = self
            .download_operations
            .get(key)
            .is_some_and(|p| p.active());
        let play = self.play_button(key);
        let local = play.is_none() && game.installed(self.library_scope(), self.host) == 1;
        let is_custom = matches!(game.source.store.as_str(), "sideload" | "emulated");
        let items = [
            (
                "quit",
                "Quit game",
                play.is_some_and(crate::game_activity::PlayButton::can_quit)
                    && self.library_scope() != 2,
            ),
            (
                "install",
                "Install",
                !busy
                    && self.library_scope() != 2
                    && raesir_backend::actions::can_install(&game.source),
            ),
            (
                "shortcut",
                "Create shortcut",
                local && game.source.launch.is_some(),
            ),
            (
                "saves",
                "Saves…",
                self.backend.save_settings().enabled
                    && self.library_scope() != 2
                    && (local || game.source.in_library),
            ),
            (
                "move",
                "Move install…",
                local && !busy && raesir_backend::moves::can_move(&game.source),
            ),
            (
                "verify",
                "Verify files",
                local && !busy && raesir_backend::moves::can_verify(&game.source),
            ),
            ("store", "View in store", game.source.store_page.is_some()),
            ("settings", "Settings…", true),
            ("edit", "Edit", is_custom),
            (
                "remove",
                "Remove from library",
                is_custom && play.is_none(),
            ),
            (
                "uninstall",
                "Uninstall",
                local && !transferring && game.source.uninstall.is_some(),
            ),
        ];
        items
            .into_iter()
            .filter_map(|(kind, label, enabled)| enabled.then_some((kind, label)))
            .collect()
    }

    pub fn game_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((key, position)) = &self.game_menu else {
            return div().into_any_element();
        };
        let actions = self.game_menu_actions(key);
        if actions.is_empty() {
            return div().into_any_element();
        }
        let focused = self.desktop_pad.focused_game_menu();
        let menu_w = 17.5;
        let x = f32::from(position.x)
            .min(self.header_state.viewport - self.zoom * menu_w)
            .max(self.zoom * 0.6);
        let y = f32::from(position.y)
            .min(self.viewport_height - self.zoom * 16.)
            .max(self.zoom * 3.8);

        let action_icon = |kind: &str| -> &'static str {
            match kind {
                "quit" => "stop",
                "install" => "install",
                "shortcut" => "external",
                "saves" => "cloud",
                "move" => "other",
                "verify" => "check",
                "store" => "shopping-cart-symbolic",
                "settings" => "cogged-wheel-system-symbolic",
                "edit" => "edit",
                "remove" | "uninstall" => "trash",
                _ => "more",
            }
        };

        div()
            .absolute()
            .inset_0()
            .child(div().absolute().inset_0().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.game_menu = None;
                    cx.notify();
                }),
            ))
            .child(
                theme::ink_popover()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(rems(menu_w))
                    .rounded(rems(1.1))
                    .p(rems(0.5))
                    .flex()
                    .flex_col()
                    .gap(rems(0.15))
                    .children(actions.into_iter().enumerate().map(|(idx, (kind, label))| {
                        let key = key.clone();
                        let destructive = matches!(kind, "remove" | "uninstall" | "quit");
                        div()
                            .id(kind)
                            .w_full()
                            .min_h(rems(2.65))
                            .px(rems(0.85))
                            .py(rems(0.45))
                            .rounded(rems(0.75))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(rems(0.65))
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .when(destructive, |d| {
                                d.text_color(rgb(theme::DANGER))
                                    .hover(|s| {
                                        s.bg(rgba(theme::DANGER_SOFT))
                                            .text_color(rgb(theme::TEXT_HI))
                                    })
                                    .child(
                                        crate::icons::icon(action_icon(kind))
                                            .size(rems(1.05))
                                            .text_color(rgb(theme::DANGER)),
                                    )
                                    .child(label)
                            })
                            .when(!destructive, |d| {
                                d.text_color(rgb(theme::TEXT_PRIMARY))
                                    .hover(|s| {
                                        s.bg(rgba(theme::HOVER_WASH))
                                            .text_color(rgb(theme::TEXT_HI))
                                    })
                                    .child(
                                        crate::icons::icon(action_icon(kind))
                                            .size(rems(1.05))
                                            .text_color(rgb(theme::TEXT_MID)),
                                    )
                                    .child(label)
                            })
                            .when(focused == Some(idx), |d| {
                                d.border_1()
                                    .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                    .bg(rgba(crate::console::glyphs::FOCUS_BG))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if kind == "settings" {
                                    this.open_game_settings(&key, window, cx);
                                } else if kind == "edit" {
                                    this.open_edit_modal(key.clone(), window, cx);
                                } else {
                                    this.action(key.clone(), kind, cx);
                                }
                            }))
                    })),
            )
            .into_any_element()
    }

    pub fn confirm_uninstall(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(target) = self.confirm.clone() else {
            return div().into_any_element();
        };
        let (title, note) = match &target {
            UninstallTarget::Provider(id) => match id {
                raesir_backend::providers::ProviderId::Xbox => (
                    "Uninstall the Xbox CLI?".into(),
                    "Removes the Ferestre CLI installed by Raesir. Your Xbox games, sign-in, and runtime are kept.".into(),
                ),
                raesir_backend::providers::ProviderId::EpicV2 => (
                    "Uninstall Epic Games Launcher v2?".into(),
                    "Removes the Epic Games Launcher v2 AppImage installed by Raesir. Your Epic games and sign-in data are kept.".into(),
                ),
                raesir_backend::providers::ProviderId::Gog => (
                    "Uninstall GOG tools?".into(),
                    "Removes gogdl and Comet installed by Raesir. Your GOG games and sign-in data are kept.".into(),
                ),
                other => (
                    format!("Uninstall {}?", other.label()),
                    "Removes the client installed by Raesir.".into(),
                ),
            },
            UninstallTarget::RemoveSideload(key) => {
                let Some(game) = self.games.iter().find(|g| &g.source.key == key) else {
                    return div().into_any_element();
                };
                (
                    format!("Remove {}?", game.title),
                    "Removes this entry from Raesir. Your files on disk are not deleted.".into(),
                )
            }
            UninstallTarget::Game(key) => {
                let Some(game) = self.games.iter().find(|g| &g.source.key == key) else {
                    return div().into_any_element();
                };
                let note = game.source.uninstall.as_ref().and_then(|a| a.note.clone())
                    .unwrap_or_else(|| {
                        let library = if game.source.store == "steam" {
                            "Steam"
                        } else {
                            raesir_backend::catalog::client_label(&game.source.client)
                        };
                        let path = game.source.installations.iter()
                            .find(|i| i.os == raesir_backend::model::Os::host() && !i.path.is_empty())
                            .map(|i| i.path.as_str());
                        let files = match path {
                            Some(path) => format!("Deletes the game files from {path}."),
                            None => "Deletes the local game files.".into(),
                        };
                        format!("{files} {} stays in your {library} library.", game.title)
                    });
                (format!("Uninstall {}?", game.title), note)
            }
        };
        let confirm_label = if matches!(target, UninstallTarget::RemoveSideload(_)) {
            "Remove"
        } else {
            "Uninstall"
        };
        let focused = self.desktop_pad.focused_confirm();
        modal(30., |panel| {
            panel
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(rems(1.25))
                        .text_color(rgb(theme::TEXT_HI))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                        .text_color(rgb(theme::TEXT_MID))
                        .whitespace_normal()
                        .child(note),
                )
                .child(
                    dialog_actions()
                        .pt(rems(0.35))
                        .child(
                            text_button("cancel-uninstall", "Cancel")
                                .text_color(rgb(theme::TEXT_MID))
                                .when(focused == Some(0), |d| {
                                    d.border_1()
                                        .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                        .bg(rgba(crate::console::glyphs::FOCUS_BG))
                                })
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.confirm = None;
                                        cx.notify();
                                    },
                                )),
                        )
                        .child(
                            text_button_base("confirm-uninstall", confirm_label)
                                .rounded_full()
                                .px(rems(1.25))
                                .bg(rgba(theme::DANGER_SOFT))
                                .text_color(rgb(theme::DANGER))
                                .font_weight(FontWeight::SEMIBOLD)
                                .hover(|s| s.bg(rgba(theme::DANGER_HOVER)).text_color(rgb(theme::TEXT_HI)))
                                .when(focused == Some(1), |d| {
                                    d.border_1()
                                        .border_color(rgba(crate::console::glyphs::FOCUS_BORDER))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm = None;
                                    match &target {
                                        UninstallTarget::Game(key) => {
                                            this.dispatch(key.clone(), "uninstall", cx)
                                        }
                                        UninstallTarget::RemoveSideload(key) => {
                                            this.remove_sideload_or_emulated_entry(key.clone(), cx)
                                        }
                                        UninstallTarget::Provider(id) => {
                                            this.uninstall_provider(*id, cx)
                                        }
                                    }
                                })),
                        ),
                )
        })
        .into_any_element()
    }
}

fn volume_banner_text(volume: &Volume, can_mount: bool) -> (String, Option<String>) {
    let ntfs = volume.filesystem.eq_ignore_ascii_case("ntfs");
    let pool = !volume.additional_devices.is_empty();
    let title = volume.label.as_deref().unwrap_or(match volume.os {
        _ if pool => "Btrfs pool",
        Os::Windows => "Windows partition",
        Os::Linux => "Linux partition",
        Os::Unknown if ntfs => "NTFS partition",
        Os::Unknown => "Linux filesystem",
    });
    let mut metadata = if pool {
        Some(format!("{} devices", volume.additional_devices.len() + 1))
    } else if can_mount {
        Some(volume.device.clone()).filter(|device| !device.is_empty())
    } else {
        Some(volume.note.clone()).filter(|note| !note.is_empty())
    };
    if let Some(bytes) = volume.size_bytes {
        let (size, unit) = if bytes >= 1 << 30 {
            (bytes as f64 / (1_u64 << 30) as f64, "GiB")
        } else {
            (bytes as f64 / (1_u64 << 20) as f64, "MiB")
        };
        let suffix = if pool {
            format!("{size:.1} {unit} raw")
        } else {
            format!("{size:.1} {unit}")
        };
        match metadata.as_mut() {
            Some(text) => text.push_str(&format!(" · {suffix}")),
            None => metadata = Some(suffix),
        }
    }
    (title.to_owned(), metadata)
}

pub(crate) fn wrap_warning_paths(text: &str) -> String {
    let mut wrapped = String::with_capacity(text.len());
    for ch in text.chars() {
        wrapped.push(ch);
        if matches!(ch, '/' | '\\' | '_') {
            wrapped.push('\u{200B}');
        }
    }
    wrapped
}

#[cfg(test)]
mod tests {
    use super::{Volume, volume_banner_text, wrap_warning_paths};

    #[test]
    fn wrap_warning_paths_inserts_soft_breaks_for_long_paths() {
        assert_eq!(
            wrap_warning_paths("/var/home/launch-logs/wargaming_WOT.log"),
            "/\u{200B}var/\u{200B}home/\u{200B}launch-logs/\u{200B}wargaming_\u{200B}WOT.log"
        );
    }

    #[test]
    fn unlabeled_mountable_partition_shows_device_and_size() {
        let volume = Volume {
            device: "/dev/nvme0n1p3".into(),
            filesystem: "ntfs".into(),
            size_bytes: Some(300 * (1_u64 << 30)),
            ..Volume::default()
        };
        let (title, metadata) = volume_banner_text(&volume, true);
        assert_eq!(title, "NTFS partition");
        assert_eq!(metadata.as_deref(), Some("/dev/nvme0n1p3 · 300.0 GiB"));

        let ext4 = Volume {
            device: "/dev/sda2".into(),
            filesystem: "ext4".into(),
            size_bytes: Some(2 * (1_u64 << 30)),
            ..Volume::default()
        };
        let (title, metadata) = volume_banner_text(&ext4, true);
        assert_eq!(title, "Linux filesystem");
        assert_eq!(metadata.as_deref(), Some("/dev/sda2 · 2.0 GiB"));
    }

    #[test]
    fn labeled_and_pool_banners_keep_existing_formatting() {
        let labeled = Volume {
            device: "/dev/nvme0n1p3".into(),
            filesystem: "ntfs".into(),
            label: Some("Games".into()),
            size_bytes: Some(500 * (1_u64 << 20)),
            ..Volume::default()
        };
        assert_eq!(
            volume_banner_text(&labeled, true),
            ("Games".into(), Some("/dev/nvme0n1p3 · 500.0 MiB".into()))
        );

        let pool = Volume {
            device: "/dev/nvme0n1p6".into(),
            additional_devices: vec!["/dev/nvme0n1p7".into()],
            filesystem: "btrfs".into(),
            size_bytes: Some(650 * (1_u64 << 30)),
            ..Volume::default()
        };
        assert_eq!(
            volume_banner_text(&pool, true),
            ("Btrfs pool".into(), Some("2 devices · 650.0 GiB raw".into()))
        );
    }
}
