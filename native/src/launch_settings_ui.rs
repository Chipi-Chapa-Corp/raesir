use crate::{
    Launcher,
    icons::icon,
    views::{dialog_actions, modal, setting_switch, text_button},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    launch_tuning::{
        CompanionProgram, GameTuning, format_env_text,
        gpu::{DetectedGpu, DlssPreset, GpuVendor, WindowsGpuPreference},
        lsfg::{FLOW_SCALES, MULTIPLIERS},
        parse_env_text,
        reshade::ReShadeInspection,
        sandbox,
        umu::ResolvedUmu,
    },
    mangohud::{MangoHudGameMode, MangoHudPreset},
    model::{LibraryGame, Os},
};

const FPS_CHOICES: [Option<u32>; 8] = [
    None,
    Some(30),
    Some(60),
    Some(90),
    Some(120),
    Some(144),
    Some(165),
    Some(240),
];

pub(crate) struct GameSettingsModalState {
    pub game: LibraryGame,
    pub tuning: GameTuning,
    pub gpus: Vec<DetectedGpu>,
    pub resolved_umu: Option<ResolvedUmu>,
    pub reshade_info: ReShadeInspection,
    pub sandbox_unavailable: Option<String>,
    pub runner_dropdown_open: bool,
    pub advanced_open: bool,
    pub scroll: ScrollHandle,
    pub umu_input: Entity<EditableTextState>,
    pub gamescope_args_input: Entity<EditableTextState>,
    pub launch_args_input: Entity<EditableTextState>,
    pub env_vars_input: Entity<EditableTextState>,
}

fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(rems(0.6))
        .py(rems(0.26))
        .rounded_full()
        .cursor_pointer()
        .text_size(rems(0.86))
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

fn compact_input(
    id: impl Into<ElementId>,
    state: &Entity<EditableTextState>,
    placeholder: &'static str,
    cx: &App,
) -> Div {
    let focus = state.focus_handle(cx);
    div()
        .w_full()
        .px(rems(0.7))
        .py(rems(0.4))
        .rounded(rems(0.65))
        .bg(rgba(0x0000004d))
        .border_1()
        .border_color(rgba(0xffffff1c))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx);
        })
        .child(
            text_input(id)
                .state(state.downgrade())
                .placeholder(placeholder)
                .placeholder_color(rgb(0x889990))
                .caret_color(rgb_to_hsla(rgb(0xf0f8f3)))
                .selection_color(rgb_to_hsla(rgba(0xffffff40)))
                .caret_blink_interval_500ms()
                .w_full()
                .text_size(rems(0.92))
                .line_height(rems(1.4))
                .text_color(rgb(0xf0f8f3)),
        )
}

impl Launcher {
    pub(crate) fn open_launch_settings(&mut self, key: String, cx: &mut Context<Self>) {
        self.menu = false;
        self.game_menu = None;
        let Some(game) = self
            .games
            .iter()
            .find(|g| g.source.key == key)
            .map(|g| g.source.clone())
        else {
            return;
        };
        let tuning = self.backend.game_tuning(&key);
        let gpus = self.backend.detected_gpus();
        let resolved_umu = self
            .backend
            .resolved_umu_id(&game, tuning.umu_game_id.as_deref());
        let reshade_info = self.backend.inspect_reshade(&game, &tuning.reshade);
        let sandbox_unavailable = sandbox::unavailable_reason();

        let umu_text = tuning.umu_game_id.clone().unwrap_or_default();
        let gs_text = tuning.gamescope_args.clone();
        let args_text = tuning.launch_args.clone();
        let env_text = format_env_text(&tuning.env_vars);

        let umu_input = cx.new(|cx| EditableTextState::new(StringStorage::from(umu_text), cx));
        let gamescope_args_input =
            cx.new(|cx| EditableTextState::new(StringStorage::from(gs_text), cx));
        let launch_args_input =
            cx.new(|cx| EditableTextState::new(StringStorage::from(args_text), cx));
        let env_vars_input = cx.new(|cx| EditableTextState::new(StringStorage::from(env_text), cx));

        self.game_settings_modal = Some(GameSettingsModalState {
            game,
            tuning,
            gpus,
            resolved_umu,
            reshade_info,
            sandbox_unavailable,
            runner_dropdown_open: false,
            advanced_open: false,
            scroll: ScrollHandle::new(),
            umu_input,
            gamescope_args_input,
            launch_args_input,
            env_vars_input,
        });
        cx.notify();
    }

    pub(crate) fn save_and_close_launch_settings(&mut self, cx: &mut Context<Self>) {
        self.sync_game_settings_inputs(cx);
        if let Some(state) = self.game_settings_modal.take()
            && let Err(err) = self
                .backend
                .set_game_tuning(&state.game.key, state.tuning)
        {
            self.notice(err, cx);
        }
        cx.notify();
    }

    fn sync_game_settings_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.game_settings_modal else {
            return;
        };
        let umu = state.umu_input.read(cx).as_str().trim().to_owned();
        state.tuning.umu_game_id = (!umu.is_empty()).then_some(umu);
        state.tuning.gamescope_args = state
            .gamescope_args_input
            .read(cx)
            .as_str()
            .trim()
            .to_owned();
        state.tuning.launch_args = state.launch_args_input.read(cx).as_str().trim().to_owned();
        state.tuning.env_vars = parse_env_text(state.env_vars_input.read(cx).as_str());
    }

    fn mutate_game_settings(
        &mut self,
        mutate: impl FnOnce(&mut GameSettingsModalState),
        cx: &mut Context<Self>,
    ) {
        self.sync_game_settings_inputs(cx);
        let Some(state) = &mut self.game_settings_modal else {
            return;
        };
        mutate(state);
        state.resolved_umu = self
            .backend
            .resolved_umu_id(&state.game, state.tuning.umu_game_id.as_deref());
        state.reshade_info = self
            .backend
            .inspect_reshade(&state.game, &state.tuning.reshade);
        let key = state.game.key.clone();
        let tuning = state.tuning.clone();
        if let Err(err) = self.backend.set_game_tuning(&key, tuning) {
            self.notice(err, cx);
        }
        cx.notify();
    }

    fn pick_path_for_game_settings(
        &mut self,
        prompt: &'static str,
        directories: bool,
        files: bool,
        apply: impl FnOnce(&mut GameSettingsModalState, String) + 'static,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                {
                    let path_str = path.to_string_lossy().into_owned();
                    this.mutate_game_settings(|s| apply(s, path_str), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn run_wine_tool_action(
        &mut self,
        kind: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self
            .game_settings_modal
            .as_ref()
            .map(|s| s.game.clone())
        else {
            return;
        };
        if kind == "run-exe" {
            let picker = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Select Windows executable (.exe) to run in prefix".into()),
            });
            let backend = self.backend.clone();
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = picker.await
                    && let Some(exe) = paths.into_iter().next()
                {
                    let res = cx
                        .background_executor()
                        .spawn(async move { backend.run_prefix_exe(&game, &exe) })
                        .await;
                    if let Err(err) = res {
                        this.update(cx, |this, cx| this.notice(err, cx)).ok();
                    }
                }
            })
            .detach();
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match kind {
                        "winecfg" => backend.run_winecfg(&game),
                        "winetricks" => backend.run_winetricks(&game, &[]),
                        _ => Ok(()),
                    }
                })
                .await;
            if let Err(err) = result {
                this.update(cx, |this, cx| this.notice(err, cx)).ok();
            }
        })
        .detach();
    }

    pub(crate) fn launch_settings_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.game_settings_modal else {
            return div().into_any_element();
        };
        let is_linux = self.host == Os::Linux;
        let tuning = &state.tuning;
        let installed_builds = if is_linux {
            self.backend.installed_proton_builds()
        } else {
            Vec::new()
        };
        let runner_label = tuning
            .runner
            .clone()
            .unwrap_or_else(|| "Automatic (Default)".into());
        let effective_prefix = self
            .backend
            .game_prefix(&state.game, tuning)
            .to_string_lossy()
            .into_owned();
        let game_key = state.game.key.clone();
        let active_vendor = tuning
            .gpu
            .device
            .as_deref()
            .and_then(|slot| state.gpus.iter().find(|g| g.pci_slot == slot))
            .or_else(|| state.gpus.iter().find(|g| g.primary))
            .or_else(|| state.gpus.first())
            .map(|g| g.vendor);

        modal(32., |panel| {
            panel
                .max_h(relative(0.86))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(rems(1.2))
                                        .truncate()
                                        .child(state.game.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.85))
                                        .text_color(rgb(0xaabdb4))
                                        .child("Launch & compatibility settings"),
                                ),
                        )
                        .child(
                            crate::header::button("close-launch-settings", "close", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.save_and_close_launch_settings(cx)
                                }),
                            ),
                        ),
                )
                .child({
                    let switch_key = game_key.clone();
                    let replay_game = std::sync::Arc::new(state.game.clone());
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.4))
                        .child(
                            chip("switch-to-metadata-settings", "Cover & metadata", false)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.save_and_close_launch_settings(cx);
                                    this.open_game_settings(&switch_key, window, cx);
                                })),
                        )
                        .child(chip("active-launch-settings", "Launch & compatibility", true))
                        .child(
                            chip("launch-switch-to-replay-settings", "Instant Replay", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.save_and_close_launch_settings(cx);
                                    this.open_replay_game_settings(replay_game.clone(), cx);
                                })),
                        )
                })
                .child(
                    div()
                        .id("game-settings-scroll")
                        .w_full()
                        .max_h(rems(34.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.75))
                                .when(is_linux, |d| {
                                    let key_for_manage = game_key.clone();
                                    let umu_badge = state.resolved_umu.as_ref().map(|r| {
                                        format!("{} ({})", r.id, r.source.label())
                                    });
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.35))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child("Runner / Proton")
                                                    .child(
                                                        text_button("runner-dropdown-btn", runner_label)
                                                            .bg(rgba(0xffffff12))
                                                            .px(rems(0.75))
                                                            .py(rems(0.35))
                                                            .text_size(rems(0.92))
                                                            .child(
                                                                icon(if state.runner_dropdown_open {
                                                                    "collapse"
                                                                } else {
                                                                    "expand"
                                                                })
                                                                .size(rems(0.95)),
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(s) =
                                                                    &mut this.game_settings_modal
                                                                {
                                                                    s.runner_dropdown_open =
                                                                        !s.runner_dropdown_open;
                                                                    cx.notify();
                                                                }
                                                            })),
                                                    ),
                                            )
                                            .when(state.runner_dropdown_open, |d| {
                                                d.child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(rems(0.2))
                                                        .p(rems(0.45))
                                                        .rounded(rems(0.8))
                                                        .bg(rgba(0x0000005c))
                                                        .child(
                                                            text_button(
                                                                "runner-opt-auto",
                                                                "Automatic (Default)",
                                                            )
                                                            .py(rems(0.35))
                                                            .text_size(rems(0.9))
                                                            .when(tuning.runner.is_none(), |b| {
                                                                b.text_color(rgb(0x9ff4bc))
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.mutate_game_settings(
                                                                    |s| {
                                                                        s.tuning.runner = None;
                                                                        s.runner_dropdown_open =
                                                                            false;
                                                                    },
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                        .children(
                                                            installed_builds
                                                                .iter()
                                                                .enumerate()
                                                                .map(|(idx, build)| {
                                                                    let bname = build.name.clone();
                                                                    let selected = tuning
                                                                        .runner
                                                                        .as_deref()
                                                                        == Some(build.name.as_str());
                                                                    text_button(
                                                                        ("runner-opt", idx),
                                                                        format!(
                                                                            "{} · {}",
                                                                            build.name,
                                                                            build.origin.label()
                                                                        ),
                                                                    )
                                                                    .py(rems(0.35))
                                                                    .text_size(rems(0.9))
                                                                    .when(selected, |b| {
                                                                        b.text_color(rgb(0x9ff4bc))
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning.runner =
                                                                                        Some(
                                                                                            bname
                                                                                                .clone(),
                                                                                        );
                                                                                    s.runner_dropdown_open =
                                                                                        false;
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .pt(rems(0.25))
                                                                .border_t_1()
                                                                .border_color(rgba(0xffffff1a))
                                                                .child(
                                                                    text_button(
                                                                        "runner-manage-builds",
                                                                        "Manage builds…",
                                                                    )
                                                                    .py(rems(0.35))
                                                                    .text_size(rems(0.9))
                                                                    .text_color(rgb(0x9ff4bc))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.save_and_close_launch_settings(cx);
                                                                            this.open_proton_manager(
                                                                                Some(
                                                                                    key_for_manage
                                                                                        .clone(),
                                                                                ),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                ),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.35))
                                            .p(rems(0.65))
                                            .rounded(rems(0.8))
                                            .bg(rgba(0xffffff0a))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(rems(0.5))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .flex_col()
                                                            .child(
                                                                div()
                                                                    .text_size(rems(0.86))
                                                                    .text_color(rgb(0xaabdb4))
                                                                    .child("Wine prefix"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(rems(0.84))
                                                                    .truncate()
                                                                    .child(effective_prefix),
                                                            ),
                                                    )
                                                    .child(
                                                        chip("prefix-browse", "Browse", false)
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.pick_path_for_game_settings(
                                                                        "Select Wine prefix folder",
                                                                        true,
                                                                        false,
                                                                        |s, path| {
                                                                            s.tuning.wine_prefix =
                                                                                Some(path);
                                                                        },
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
                                                    .child(chip("prefix-winecfg", "Winecfg", false).on_click(
                                                        cx.listener(|this, _, _, cx| {
                                                            this.run_wine_tool_action("winecfg", cx);
                                                        }),
                                                    ))
                                                    .child(chip("prefix-winetricks", "Winetricks", false).on_click(
                                                        cx.listener(|this, _, _, cx| {
                                                            this.run_wine_tool_action(
                                                                "winetricks",
                                                                cx,
                                                            );
                                                        }),
                                                    ))
                                                    .child(chip("prefix-run-exe", "Run .exe", false).on_click(
                                                        cx.listener(|this, _, _, cx| {
                                                            this.run_wine_tool_action("run-exe", cx);
                                                        }),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.3))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_size(rems(0.88))
                                                            .text_color(rgb(0xaabdb4))
                                                            .child("umu GAMEID"),
                                                    )
                                                    .when_some(umu_badge, |d, badge| {
                                                        d.child(
                                                            div()
                                                                .text_size(rems(0.82))
                                                                .text_color(rgb(0x9ff4bc))
                                                                .child(badge),
                                                        )
                                                    }),
                                            )
                                            .child(compact_input(
                                                "umu-id-input",
                                                &state.umu_input,
                                                "Auto-resolved (or enter Steam AppID / umu-...)",
                                                cx,
                                            )),
                                    )
                                })
                                .when(is_linux, |d| {
                                    let key_for_mh = game_key.clone();
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(rems(0.15))
                                            .child(
                                                setting_switch(
                                                    "gs-gamescope",
                                                    "Gamescope",
                                                    tuning.gamescope,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mutate_game_settings(
                                                        |s| s.tuning.gamescope = !s.tuning.gamescope,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .when(tuning.gamescope, |d| {
                                                d.child(compact_input(
                                                    "gamescope-args-input",
                                                    &state.gamescope_args_input,
                                                    "Gamescope flags (e.g. -W 2560 -H 1440 -f)",
                                                    cx,
                                                ))
                                            })
                                            .child(
                                                setting_switch(
                                                    "gs-gamemode",
                                                    "GameMode",
                                                    tuning.gamemode,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mutate_game_settings(
                                                        |s| s.tuning.gamemode = !s.tuning.gamemode,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .py(rems(0.5))
                                                    .child("MangoHud")
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(rems(0.3))
                                                            .children(
                                                                [
                                                                    MangoHudGameMode::Global,
                                                                    MangoHudGameMode::Enabled,
                                                                    MangoHudGameMode::Disabled,
                                                                ]
                                                                .into_iter()
                                                                .enumerate()
                                                                .map(|(idx, mode)| {
                                                                    chip(
                                                                        ("gs-mh-mode", idx),
                                                                        mode.label(),
                                                                        tuning.mangohud.mode
                                                                            == mode,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning
                                                                                        .mangohud
                                                                                        .mode =
                                                                                        mode;
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                }),
                                                            )
                                                            .child(
                                                                chip(
                                                                    "gs-mh-config",
                                                                    "Configure…",
                                                                    false,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.save_and_close_launch_settings(cx);
                                                                        this.open_mangohud_settings(
                                                                            Some(
                                                                                key_for_mh.clone(),
                                                                            ),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            )
                                            .when(
                                                tuning.mangohud.mode == MangoHudGameMode::Enabled,
                                                |d| {
                                                    d.child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .gap(rems(0.3))
                                                            .pb(rems(0.35))
                                                            .children(
                                                                [
                                                                    MangoHudPreset::Raesir,
                                                                    MangoHudPreset::Minimal,
                                                                    MangoHudPreset::Compact,
                                                                    MangoHudPreset::Detailed,
                                                                ]
                                                                .into_iter()
                                                                .enumerate()
                                                                .map(|(idx, preset)| {
                                                                    chip(
                                                                        ("gs-mh-preset", idx),
                                                                        preset.label(),
                                                                        tuning.mangohud.preset
                                                                            == Some(preset),
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning
                                                                                        .mangohud
                                                                                        .preset =
                                                                                        Some(
                                                                                            preset,
                                                                                        );
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                }),
                                                            ),
                                                    )
                                                },
                                            )
                                            .child(
                                                setting_switch(
                                                    "gs-sandbox",
                                                    "Sandbox (bwrap)",
                                                    tuning.sandbox.enabled,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mutate_game_settings(
                                                        |s| {
                                                            s.tuning.sandbox.enabled =
                                                                !s.tuning.sandbox.enabled
                                                        },
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .when(tuning.sandbox.enabled, |d| {
                                                d.child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(rems(0.35))
                                                        .pb(rems(0.35))
                                                        .when_some(
                                                            state.sandbox_unavailable.clone(),
                                                            |d, why| {
                                                                d.child(
                                                                    div()
                                                                        .text_size(rems(0.84))
                                                                        .text_color(rgb(0xffcf70))
                                                                        .whitespace_normal()
                                                                        .child(why),
                                                                )
                                                            },
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap(rems(0.3))
                                                                .child(
                                                                    chip(
                                                                        "sb-net",
                                                                        "Network",
                                                                        tuning.sandbox.network,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning
                                                                                        .sandbox
                                                                                        .network =
                                                                                        !s.tuning
                                                                                            .sandbox
                                                                                            .network;
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                                .child(
                                                                    chip(
                                                                        "sb-game-dir",
                                                                        "Write game dir",
                                                                        tuning.sandbox.game_folder,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning
                                                                                        .sandbox
                                                                                        .game_folder =
                                                                                        !s.tuning
                                                                                            .sandbox
                                                                                            .game_folder;
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                                .child(
                                                                    chip(
                                                                        "sb-shared",
                                                                        "Shared folders",
                                                                        tuning
                                                                            .sandbox
                                                                            .shared_folders,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning
                                                                                        .sandbox
                                                                                        .shared_folders =
                                                                                        !s.tuning
                                                                                            .sandbox
                                                                                            .shared_folders;
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                                .child(
                                                                    chip(
                                                                        "sb-devices",
                                                                        "All devices",
                                                                        tuning.sandbox.devices,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.mutate_game_settings(
                                                                                |s| {
                                                                                    s.tuning
                                                                                        .sandbox
                                                                                        .devices =
                                                                                        !s.tuning
                                                                                            .sandbox
                                                                                            .devices;
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                ),
                                                        ),
                                                )
                                            })
                                            .child(
                                                setting_switch(
                                                    "gs-reshade",
                                                    "ReShade",
                                                    tuning.reshade.enabled,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mutate_game_settings(
                                                        |s| {
                                                            s.tuning.reshade.enabled =
                                                                !s.tuning.reshade.enabled
                                                        },
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .when(tuning.reshade.enabled, |d| {
                                                let api_text = match (
                                                    state.reshade_info.detected_api,
                                                    state.reshade_info.arch,
                                                ) {
                                                    (Some(api), Some(arch)) => {
                                                        format!(
                                                            "Detected: {} · {}",
                                                            api.label(),
                                                            arch.label()
                                                        )
                                                    }
                                                    (Some(api), None) => {
                                                        format!("Detected: {}", api.label())
                                                    }
                                                    _ => "Render API will default to DXGI".into(),
                                                };
                                                d.child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(rems(0.3))
                                                        .pb(rems(0.35))
                                                        .child(
                                                            div()
                                                                .text_size(rems(0.84))
                                                                .text_color(rgb(0x9fb2a8))
                                                                .child(api_text),
                                                        )
                                                        .when_some(
                                                            state.reshade_info.warning.clone(),
                                                            |d, warn| {
                                                                d.child(
                                                                    div()
                                                                        .text_size(rems(0.84))
                                                                        .text_color(rgb(0xffcf70))
                                                                        .whitespace_normal()
                                                                        .child(warn),
                                                                )
                                                                .when(
                                                                    state
                                                                        .reshade_info
                                                                        .anticheat
                                                                        .is_some(),
                                                                    |d| {
                                                                        d.child(
                                                                            chip(
                                                                                "reshade-allow-ac",
                                                                                if tuning
                                                                                    .reshade
                                                                                    .allow_with_anticheat
                                                                                {
                                                                                    "Anti-cheat override active"
                                                                                } else {
                                                                                    "Allow with anti-cheat"
                                                                                },
                                                                                tuning
                                                                                    .reshade
                                                                                    .allow_with_anticheat,
                                                                            )
                                                                            .on_click(cx.listener(
                                                                                |this, _, _, cx| {
                                                                                    this.mutate_game_settings(
                                                                                        |s| {
                                                                                            s.tuning.reshade.allow_with_anticheat = !s.tuning.reshade.allow_with_anticheat;
                                                                                        },
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                        )
                                                                    },
                                                                )
                                                            },
                                                        ),
                                                )
                                            })
                                            .child(
                                                setting_switch(
                                                    "gs-lsfg",
                                                    "Lossless Scaling (lsfg-vk)",
                                                    tuning.lsfg.enabled,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mutate_game_settings(
                                                        |s| {
                                                            s.tuning.lsfg.enabled =
                                                                !s.tuning.lsfg.enabled
                                                        },
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .when(tuning.lsfg.enabled, |d| {
                                                d.child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap(rems(0.3))
                                                        .pb(rems(0.35))
                                                        .children(
                                                            MULTIPLIERS.into_iter().map(|m| {
                                                                chip(
                                                                    ("lsfg-mul", m as usize),
                                                                    format!("{m}×"),
                                                                    tuning.lsfg.multiplier == m,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.mutate_game_settings(
                                                                            |s| {
                                                                                s.tuning
                                                                                    .lsfg
                                                                                    .multiplier = m
                                                                            },
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                            }),
                                                        )
                                                        .children(
                                                            FLOW_SCALES.into_iter().map(|f| {
                                                                chip(
                                                                    ("lsfg-flow", f as usize),
                                                                    format!("Flow {f}%"),
                                                                    tuning.lsfg.flow_scale == f,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.mutate_game_settings(
                                                                            |s| {
                                                                                s.tuning
                                                                                    .lsfg
                                                                                    .flow_scale = f
                                                                            },
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                            }),
                                                        )
                                                        .child(
                                                            chip(
                                                                "lsfg-perf",
                                                                "Performance",
                                                                tuning.lsfg.performance,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning
                                                                                .lsfg
                                                                                .performance = !s
                                                                                .tuning
                                                                                .lsfg
                                                                                .performance
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                )
                                            }),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.35))
                                        .child(
                                            div()
                                                .text_size(rems(0.88))
                                                .text_color(rgb(0xaabdb4))
                                                .child("FPS limit"),
                                        )
                                        .child(div().flex().flex_wrap().gap(rems(0.3)).children(
                                            FPS_CHOICES.into_iter().enumerate().map(
                                                |(idx, limit)| {
                                                    let label = match limit {
                                                        Some(n) => format!("{n}"),
                                                        None => "Off".into(),
                                                    };
                                                    chip(
                                                        ("gs-fps", idx),
                                                        label,
                                                        tuning.fps_limit == limit,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.mutate_game_settings(
                                                            |s| s.tuning.fps_limit = limit,
                                                            cx,
                                                        );
                                                    }))
                                                },
                                            ),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.35))
                                        .child(
                                            div()
                                                .text_size(rems(0.88))
                                                .text_color(rgb(0xaabdb4))
                                                .child("GPU"),
                                        )
                                        .when(is_linux, |d| {
                                            let allow_nv = active_vendor.is_none()
                                                || active_vendor == Some(GpuVendor::Nvidia);
                                            let allow_amd = active_vendor.is_none()
                                                || active_vendor == Some(GpuVendor::Amd);
                                            let allow_mesa =
                                                active_vendor != Some(GpuVendor::Nvidia);
                                            d.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(rems(0.3))
                                                    .child(
                                                        chip(
                                                            "gpu-dev-auto",
                                                            "System default",
                                                            tuning.gpu.device.is_none(),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.mutate_game_settings(
                                                                |s| s.tuning.gpu.device = None,
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                    .children(state.gpus.iter().enumerate().map(
                                                        |(idx, gpu)| {
                                                            let slot = gpu.pci_slot.clone();
                                                            chip(
                                                                ("gpu-dev", idx),
                                                                gpu.name.clone(),
                                                                tuning.gpu.device.as_deref()
                                                                    == Some(gpu.pci_slot.as_str()),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning.gpu.device =
                                                                                Some(slot.clone())
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(rems(0.3))
                                                    .when(allow_nv, |d| {
                                                        d.child(
                                                            chip(
                                                                "gpu-smooth-motion",
                                                                "Smooth Motion",
                                                                tuning.gpu.smooth_motion,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning
                                                                                .gpu
                                                                                .smooth_motion = !s
                                                                                .tuning
                                                                                .gpu
                                                                                .smooth_motion
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            chip(
                                                                "gpu-reflex",
                                                                "Reflex",
                                                                tuning.gpu.reflex,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning.gpu.reflex = !s
                                                                                .tuning
                                                                                .gpu
                                                                                .reflex
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            chip(
                                                                "gpu-dlss",
                                                                "DLSS Upgrade",
                                                                tuning.gpu.dlss_upgrade,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning
                                                                                .gpu
                                                                                .dlss_upgrade = !s
                                                                                .tuning
                                                                                .gpu
                                                                                .dlss_upgrade
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .when(tuning.gpu.dlss_upgrade, |d| {
                                                            let cur = tuning.gpu.dlss_preset;
                                                            d.child(
                                                                chip(
                                                                    "gpu-dlss-preset",
                                                                    cur.label(),
                                                                    cur != DlssPreset::Game,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let pos = DlssPreset::ALL
                                                                            .iter()
                                                                            .position(|&p| p == cur)
                                                                            .unwrap_or(0);
                                                                        let next = DlssPreset::ALL
                                                                            [(pos + 1)
                                                                                % DlssPreset::ALL
                                                                                    .len()];
                                                                        this.mutate_game_settings(
                                                                            |s| {
                                                                                s.tuning
                                                                                    .gpu
                                                                                    .dlss_preset =
                                                                                    next
                                                                            },
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                    })
                                                    .when(allow_amd, |d| {
                                                        d.child(
                                                            chip(
                                                                "gpu-fsr4",
                                                                "FSR 4 Upgrade",
                                                                tuning.gpu.fsr4_upgrade,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning
                                                                                .gpu
                                                                                .fsr4_upgrade = !s
                                                                                .tuning
                                                                                .gpu
                                                                                .fsr4_upgrade
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .child(
                                                        chip(
                                                            "gpu-xess",
                                                            "XeSS Upgrade",
                                                            tuning.gpu.xess_upgrade,
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.mutate_game_settings(
                                                                |s| {
                                                                    s.tuning.gpu.xess_upgrade =
                                                                        !s.tuning.gpu.xess_upgrade
                                                                },
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                    .when(allow_mesa, |d| {
                                                        d.child(
                                                            chip(
                                                                "gpu-antilag",
                                                                "Anti-Lag",
                                                                tuning.gpu.anti_lag,
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.mutate_game_settings(
                                                                        |s| {
                                                                            s.tuning.gpu.anti_lag =
                                                                                !s.tuning
                                                                                    .gpu
                                                                                    .anti_lag
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    }),
                                            )
                                        })
                                        .when(!is_linux, |d| {
                                            d.child(div().flex().flex_wrap().gap(rems(0.3)).children(
                                                WindowsGpuPreference::ALL
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(idx, pref)| {
                                                        chip(
                                                            ("win-gpu-pref", idx),
                                                            pref.label(),
                                                            tuning.gpu.windows_preference == pref,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.mutate_game_settings(
                                                                    |s| {
                                                                        s.tuning
                                                                            .gpu
                                                                            .windows_preference =
                                                                            pref
                                                                    },
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                    }),
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .pt(rems(0.45))
                                        .border_t_1()
                                        .border_color(rgba(0xffffff1a))
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.5))
                                        .child(
                                            div()
                                                .id("gs-advanced-toggle")
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .cursor_pointer()
                                                .py(rems(0.3))
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child("Advanced"),
                                                )
                                                .child(
                                                    icon(if state.advanced_open {
                                                        "collapse"
                                                    } else {
                                                        "expand"
                                                    })
                                                    .size(rems(1.0)),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(s) = &mut this.game_settings_modal {
                                                        s.advanced_open = !s.advanced_open;
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                        .when(state.advanced_open, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(rems(0.55))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(rems(0.25))
                                                            .child(
                                                                div()
                                                                    .text_size(rems(0.86))
                                                                    .text_color(rgb(0xaabdb4))
                                                                    .child("Launch arguments"),
                                                            )
                                                            .child(compact_input(
                                                                "gs-launch-args",
                                                                &state.launch_args_input,
                                                                "-dx11 --skip-intro",
                                                                cx,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(rems(0.25))
                                                            .child(
                                                                div()
                                                                    .text_size(rems(0.86))
                                                                    .text_color(rgb(0xaabdb4))
                                                                    .child(
                                                                        "Environment variables (KEY=VALUE per line)",
                                                                    ),
                                                            )
                                                            .child(compact_input(
                                                                "gs-env-vars",
                                                                &state.env_vars_input,
                                                                "PROTON_ENABLE_NVAPI=1",
                                                                cx,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(rems(0.5))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(rems(0.88))
                                                                    .child(format!(
                                                                        "Pre-launch: {}",
                                                                        tuning
                                                                            .pre_launch_script
                                                                            .as_deref()
                                                                            .unwrap_or("None")
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .gap(rems(0.25))
                                                                    .child(
                                                                        chip(
                                                                            "pick-pre-script",
                                                                            "Pick",
                                                                            false,
                                                                        )
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.pick_path_for_game_settings(
                                                                                    "Choose pre-launch script",
                                                                                    false,
                                                                                    true,
                                                                                    |s, p| {
                                                                                        s.tuning.pre_launch_script = Some(p);
                                                                                    },
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                    )
                                                                    .when(
                                                                        tuning
                                                                            .pre_launch_script
                                                                            .is_some(),
                                                                        |d| {
                                                                            d.child(
                                                                                chip(
                                                                                    "clear-pre-script",
                                                                                    "Clear",
                                                                                    false,
                                                                                )
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.mutate_game_settings(
                                                                                            |s| s.tuning.pre_launch_script = None,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                )),
                                                                            )
                                                                        },
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(rems(0.5))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(rems(0.88))
                                                                    .child(format!(
                                                                        "Post-launch: {}",
                                                                        tuning
                                                                            .post_launch_script
                                                                            .as_deref()
                                                                            .unwrap_or("None")
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .gap(rems(0.25))
                                                                    .child(
                                                                        chip(
                                                                            "pick-post-script",
                                                                            "Pick",
                                                                            false,
                                                                        )
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.pick_path_for_game_settings(
                                                                                    "Choose post-launch script",
                                                                                    false,
                                                                                    true,
                                                                                    |s, p| {
                                                                                        s.tuning.post_launch_script = Some(p);
                                                                                    },
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                    )
                                                                    .when(
                                                                        tuning
                                                                            .post_launch_script
                                                                            .is_some(),
                                                                        |d| {
                                                                            d.child(
                                                                                chip(
                                                                                    "clear-post-script",
                                                                                    "Clear",
                                                                                    false,
                                                                                )
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.mutate_game_settings(
                                                                                            |s| s.tuning.post_launch_script = None,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                )),
                                                                            )
                                                                        },
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(rems(0.3))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .child(
                                                                        div()
                                                                            .text_size(rems(0.86))
                                                                            .text_color(rgb(
                                                                                0xaabdb4,
                                                                            ))
                                                                            .child(
                                                                                "Companion programs",
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        chip(
                                                                            "add-companion",
                                                                            "Add…",
                                                                            false,
                                                                        )
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.pick_path_for_game_settings(
                                                                                    "Choose companion program",
                                                                                    false,
                                                                                    true,
                                                                                    |s, p| {
                                                                                        s.tuning.companions.push(CompanionProgram {
                                                                                            path: p,
                                                                                            args: String::new(),
                                                                                        });
                                                                                    },
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                    ),
                                                            )
                                                            .children(
                                                                tuning
                                                                    .companions
                                                                    .iter()
                                                                    .enumerate()
                                                                    .map(|(idx, comp)| {
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_between()
                                                                            .gap(rems(0.4))
                                                                            .px(rems(0.55))
                                                                            .py(rems(0.25))
                                                                            .rounded(rems(0.55))
                                                                            .bg(rgba(0xffffff0a))
                                                                            .child(
                                                                                div()
                                                                                    .flex_1()
                                                                                    .min_w_0()
                                                                                    .truncate()
                                                                                    .text_size(
                                                                                        rems(0.85),
                                                                                    )
                                                                                    .child(
                                                                                        comp.path
                                                                                            .clone(),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                chip(
                                                                                    (
                                                                                        "rm-comp",
                                                                                        idx,
                                                                                    ),
                                                                                    "Remove",
                                                                                    false,
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              _,
                                                                                              cx| {
                                                                                            this.mutate_game_settings(
                                                                                                |s| {
                                                                                                    if idx < s.tuning.companions.len() {
                                                                                                        s.tuning.companions.remove(idx);
                                                                                                    }
                                                                                                },
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                            )
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                        }),
                                ),
                        ),
                )
                .child(
                    dialog_actions()
                        .child(text_button("gs-reset", "Reset").on_click(cx.listener(
                            |this, _, _, cx| {
                                let key = this
                                    .game_settings_modal
                                    .as_ref()
                                    .map(|s| s.game.key.clone());
                                if let Some(key) = key {
                                    let _ = this
                                        .backend
                                        .set_game_tuning(&key, GameTuning::default());
                                    this.open_launch_settings(key, cx);
                                }
                            },
                        )))
                        .child(
                            text_button("gs-done", "Done")
                                .bg(rgba(0x9ff4bc28))
                                .text_color(rgb(0x9ff4bc))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_and_close_launch_settings(cx)
                                })),
                        ),
                )
        })
        .into_any_element()
    }
}
