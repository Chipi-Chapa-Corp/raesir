use crate::{
    Launcher,
    header::{button, button_tooltip, spinner},
    views::{choice_chip, dialog_actions, modal, text_button},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, StringStorage, text_input};
use raesir_backend::{
    emulation::{
        DetectedEmulator, LaunchKind,
        catalog::{definition, definition_profile, definitions},
    },
    model::Os,
    sideload::{EmulatedEditInfo, RomFolder, RomOverride, SideloadGame, suggest_title_from_path},
};
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ModalMode {
    AddGame,
    RomFolder,
    EditGame { id: String },
    EditEmulated(EmulatedEditInfo),
}

pub(crate) struct SideloadModal {
    pub mode: ModalMode,
    pub title: Entity<EditableTextState>,
    pub target: Entity<EditableTextState>,
    pub args: Entity<EditableTextState>,
    pub working_dir: Entity<EditableTextState>,
    pub cover: Entity<EditableTextState>,
    pub rom_dir: Entity<EditableTextState>,
    pub emu_executable: Entity<EditableTextState>,
    pub emu_args: Entity<EditableTextState>,
    pub emu_extensions: Entity<EditableTextState>,
    pub emu_name: Entity<EditableTextState>,
    pub detected: Vec<DetectedEmulator>,
    pub existing_folders: Vec<RomFolder>,
    pub detecting: bool,
    pub selected_emulator: String,
    pub selected_profile: String,
    pub selected_launch_kind: LaunchKind,
    pub selected_flatpak_id: Option<String>,
    pub customize_emulator: bool,
    pub error: Option<String>,
    pub busy: bool,
    pub scroll: ScrollHandle,
}

fn new_input(initial: &str, cx: &mut Context<Launcher>) -> Entity<EditableTextState> {
    let text = initial.to_owned();
    cx.new(|cx| {
        let mut state = EditableTextState::new(StringStorage::default(), cx);
        if !text.is_empty() {
            state.emplace(&text, cx);
        }
        state
    })
}

fn input_field(
    box_id: &'static str,
    input_id: &'static str,
    state: &Entity<EditableTextState>,
    placeholder: &'static str,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let focus = state.focus_handle(cx);
    let active = focus.is_focused(window);
    div()
        .id(box_id)
        .flex_1()
        .min_w_0()
        .min_h(rems(2.65))
        .flex()
        .items_center()
        .rounded(rems(0.7))
        .px(rems(0.85))
        .py(rems(0.5))
        .bg(if active {
            rgba(0xffffff20)
        } else {
            rgba(0xffffff12)
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx);
        })
        .child(
            text_input(input_id)
                .state(state.downgrade())
                .placeholder(placeholder)
                .placeholder_color(rgb(0x9cb0a6))
                .caret_color(rgb_to_hsla(rgb(0xf0f8f3)))
                .selection_color(rgb_to_hsla(rgba(0xffffff40)))
                .caret_blink_interval_500ms()
                .w_full()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_x_scroll()
                .line_height(rems(1.5))
                .text_color(rgb(0xf0f8f3)),
        )
}

fn field_label(label: &'static str) -> Div {
    div()
        .text_color(rgb(0xc8d2cd))
        .child(label)
}

impl Launcher {
    pub(crate) fn open_add_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = false;
        self.game_menu = None;
        self.providers_open = false;

        let initial_def = definitions()[0];
        let initial_profile = initial_def.profiles[0];
        let existing_folders = self.backend.sideload_store().rom_folders;
        let title = new_input("", cx);
        let target = new_input("", cx);
        let args = new_input("", cx);
        let working_dir = new_input("", cx);
        let cover = new_input("", cx);
        let rom_dir = new_input("", cx);
        let emu_executable = new_input("", cx);
        let emu_args = new_input(initial_profile.arguments, cx);
        let emu_extensions = new_input(&initial_profile.extensions.join(", "), cx);
        let emu_name = new_input("", cx);

        window.focus(&target.focus_handle(cx), cx);
        self.sideload_modal = Some(SideloadModal {
            mode: ModalMode::AddGame,
            title,
            target,
            args,
            working_dir,
            cover,
            rom_dir,
            emu_executable,
            emu_args,
            emu_extensions,
            emu_name,
            detected: Vec::new(),
            existing_folders,
            detecting: true,
            selected_emulator: initial_def.id.into(),
            selected_profile: initial_profile.id.into(),
            selected_launch_kind: LaunchKind::Native,
            selected_flatpak_id: None,
            customize_emulator: false,
            error: None,
            busy: false,
            scroll: ScrollHandle::new(),
        });
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let detected = cx
                .background_executor()
                .spawn(async move { backend.detect_emulators() })
                .await;
            this.update(cx, |this, cx| {
                let first_id = detected.first().map(|d| d.definition_id.clone());
                if let Some(modal) = &mut this.sideload_modal {
                    modal.detected = detected;
                    modal.detecting = false;
                    if let Some(id) = first_id {
                        this.select_emulator_in_modal(&id, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn open_edit_modal(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.game_menu = None;
        if let Some(game) = self.backend.find_sideload_game(&key) {
            let title = new_input(&game.title, cx);
            let target = new_input(&game.target, cx);
            let args = new_input(&game.args, cx);
            let working_dir = new_input(game.working_dir.as_deref().unwrap_or(""), cx);
            let cover = new_input(game.cover.as_deref().unwrap_or(""), cx);
            window.focus(&title.focus_handle(cx), cx);
            self.sideload_modal = Some(SideloadModal {
                mode: ModalMode::EditGame { id: game.id },
                title,
                target,
                args,
                working_dir,
                cover,
                rom_dir: new_input("", cx),
                emu_executable: new_input("", cx),
                emu_args: new_input("", cx),
                emu_extensions: new_input("", cx),
                emu_name: new_input("", cx),
                detected: Vec::new(),
                existing_folders: Vec::new(),
                detecting: false,
                selected_emulator: String::new(),
                selected_profile: String::new(),
                selected_launch_kind: LaunchKind::Native,
                selected_flatpak_id: None,
                customize_emulator: false,
                error: None,
                busy: false,
                scroll: ScrollHandle::new(),
            });
            cx.notify();
        } else if let Some(info) = self.backend.find_emulated_entry(&key) {
            let title = new_input(&info.title, cx);
            let args = new_input(
                info.custom_args_template
                    .as_deref()
                    .unwrap_or(&info.default_args_template),
                cx,
            );
            let cover = new_input(info.cover.as_deref().unwrap_or(""), cx);
            window.focus(&title.focus_handle(cx), cx);
            self.sideload_modal = Some(SideloadModal {
                mode: ModalMode::EditEmulated(info),
                title,
                target: new_input("", cx),
                args,
                working_dir: new_input("", cx),
                cover,
                rom_dir: new_input("", cx),
                emu_executable: new_input("", cx),
                emu_args: new_input("", cx),
                emu_extensions: new_input("", cx),
                emu_name: new_input("", cx),
                detected: Vec::new(),
                existing_folders: Vec::new(),
                detecting: false,
                selected_emulator: String::new(),
                selected_profile: String::new(),
                selected_launch_kind: LaunchKind::Native,
                selected_flatpak_id: None,
                customize_emulator: false,
                error: None,
                busy: false,
                scroll: ScrollHandle::new(),
            });
            cx.notify();
        } else {
            self.notice("Could not load this game's settings".into(), cx);
        }
    }

    pub(crate) fn close_sideload_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sideload_modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        self.sideload_modal = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn select_emulator_in_modal(&mut self, def_id: &str, cx: &mut Context<Self>) {
        let Some(modal) = &mut self.sideload_modal else {
            return;
        };
        let Some(def) = definition(def_id) else {
            return;
        };
        let profile = def.profiles[0];
        let detected = modal
            .detected
            .iter()
            .find(|d| d.definition_id == def_id)
            .cloned();
        modal.selected_emulator = def.id.into();
        modal.selected_profile = profile.id.into();
        modal.error = None;
        if let Some(det) = detected {
            modal.selected_launch_kind = det.launch_kind;
            modal.selected_flatpak_id = det.flatpak_id.clone();
            let exe_text = det.flatpak_id.unwrap_or(det.executable);
            modal
                .emu_executable
                .update(cx, |s, cx| s.emplace(&exe_text, cx));
            modal.customize_emulator = false;
        } else {
            modal.selected_launch_kind = LaunchKind::Native;
            modal.selected_flatpak_id = None;
            modal.emu_executable.update(cx, |s, cx| s.emplace("", cx));
            modal.customize_emulator = true;
        }
        modal
            .emu_args
            .update(cx, |s, cx| s.emplace(profile.arguments, cx));
        let exts = profile.extensions.join(", ");
        modal
            .emu_extensions
            .update(cx, |s, cx| s.emplace(&exts, cx));
        cx.notify();
    }

    fn select_profile_in_modal(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let Some(modal) = &mut self.sideload_modal else {
            return;
        };
        let Some(profile) = definition_profile(&modal.selected_emulator, profile_id) else {
            return;
        };
        modal.selected_profile = profile.id.into();
        modal
            .emu_args
            .update(cx, |s, cx| s.emplace(profile.arguments, cx));
        let exts = profile.extensions.join(", ");
        modal
            .emu_extensions
            .update(cx, |s, cx| s.emplace(&exts, cx));
        cx.notify();
    }

    fn browse_sideload_path(
        &mut self,
        field: &'static str,
        files: bool,
        directories: bool,
        prompt: &'static str,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let result = paths.await;
            this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                {
                    this.apply_browsed_path(field, path, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_browsed_path(&mut self, field: &str, path: PathBuf, cx: &mut Context<Self>) {
        let Some(modal) = &mut self.sideload_modal else {
            return;
        };
        let path_str = path.to_string_lossy().into_owned();
        match field {
            "target" => {
                modal.target.update(cx, |s, cx| s.emplace(&path_str, cx));
                if modal.title.read(cx).as_str().trim().is_empty() {
                    let suggested = suggest_title_from_path(&path);
                    if !suggested.is_empty() {
                        modal.title.update(cx, |s, cx| s.emplace(&suggested, cx));
                    }
                }
                if modal.working_dir.read(cx).as_str().trim().is_empty() {
                    let dir = if path.is_dir() {
                        Some(path.clone())
                    } else {
                        path.parent().map(PathBuf::from)
                    };
                    if let Some(dir) = dir {
                        let dir_str = dir.to_string_lossy().into_owned();
                        modal
                            .working_dir
                            .update(cx, |s, cx| s.emplace(&dir_str, cx));
                    }
                }
            }
            "working_dir" => {
                modal
                    .working_dir
                    .update(cx, |s, cx| s.emplace(&path_str, cx));
            }
            "cover" => {
                modal.cover.update(cx, |s, cx| s.emplace(&path_str, cx));
            }
            "rom_dir" => {
                modal.rom_dir.update(cx, |s, cx| s.emplace(&path_str, cx));
            }
            "emu_executable" => {
                modal.selected_launch_kind = LaunchKind::Native;
                modal.selected_flatpak_id = None;
                modal
                    .emu_executable
                    .update(cx, |s, cx| s.emplace(&path_str, cx));
            }
            "srm_config" => {
                this_import_srm(self, Some(path), cx);
            }
            _ => {}
        }
    }

    fn submit_sideload_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = &mut self.sideload_modal else {
            return;
        };
        if modal.busy {
            return;
        }
        modal.error = None;
        match modal.mode.clone() {
            ModalMode::AddGame => {
                let game = SideloadGame {
                    id: String::new(),
                    title: modal.title.read(cx).as_str().to_owned(),
                    target: modal.target.read(cx).as_str().to_owned(),
                    args: modal.args.read(cx).as_str().to_owned(),
                    working_dir: Some(modal.working_dir.read(cx).as_str().to_owned()),
                    cover: Some(modal.cover.read(cx).as_str().to_owned()),
                    os: Os::host(),
                };
                modal.busy = true;
                let backend = self.backend.clone();
                let focus = self.focus.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.save_sideload_game(game) })
                        .await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok(report) => {
                                this.sideload_modal = None;
                                this.apply_report(report, cx);
                                this.notice("Game added to library.".into(), cx);
                            }
                            Err(err) => {
                                if let Some(modal) = &mut this.sideload_modal {
                                    modal.busy = false;
                                    modal.error = Some(err);
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                window.focus(&focus, cx);
                cx.notify();
            }
            ModalMode::EditGame { id } => {
                let game = SideloadGame {
                    id,
                    title: modal.title.read(cx).as_str().to_owned(),
                    target: modal.target.read(cx).as_str().to_owned(),
                    args: modal.args.read(cx).as_str().to_owned(),
                    working_dir: Some(modal.working_dir.read(cx).as_str().to_owned()),
                    cover: Some(modal.cover.read(cx).as_str().to_owned()),
                    os: Os::host(),
                };
                modal.busy = true;
                let backend = self.backend.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.save_sideload_game(game) })
                        .await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok(report) => {
                                this.sideload_modal = None;
                                this.apply_report(report, cx);
                                this.notice("Game updated.".into(), cx);
                            }
                            Err(err) => {
                                if let Some(modal) = &mut this.sideload_modal {
                                    modal.busy = false;
                                    modal.error = Some(err);
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                cx.notify();
            }
            ModalMode::EditEmulated(info) => {
                let raw_title = modal.title.read(cx).as_str().trim().to_owned();
                if raw_title.is_empty() {
                    modal.error = Some("Enter a title for the game".into());
                    cx.notify();
                    return;
                }
                let raw_args = modal.args.read(cx).as_str().trim().to_owned();
                let args_override = (!raw_args.is_empty()
                    && raw_args != info.default_args_template)
                    .then_some(raw_args);
                let cover = modal.cover.read(cx).as_str().trim().to_owned();
                let ov = RomOverride {
                    title: Some(raw_title),
                    cover: (!cover.is_empty()).then_some(cover),
                    args_template: args_override,
                };
                modal.busy = true;
                let rom_id = info.rom_id;
                let backend = self.backend.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.update_emulated_override(&rom_id, ov) })
                        .await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok(report) => {
                                this.sideload_modal = None;
                                this.apply_report(report, cx);
                                this.notice("Emulated game updated.".into(), cx);
                            }
                            Err(err) => {
                                if let Some(modal) = &mut this.sideload_modal {
                                    modal.busy = false;
                                    modal.error = Some(err);
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                cx.notify();
            }
            ModalMode::RomFolder => {
                let def_id = modal.selected_emulator.clone();
                let profile_id = modal.selected_profile.clone();
                let profile = definition_profile(&def_id, &profile_id);
                let raw_exe = modal.emu_executable.read(cx).as_str().trim().to_owned();
                let (launch_kind, executable, flatpak_id) =
                    if modal.selected_launch_kind == LaunchKind::Flatpak
                        && modal.selected_flatpak_id.as_deref() == Some(raw_exe.as_str())
                    {
                        (LaunchKind::Flatpak, "flatpak".into(), Some(raw_exe))
                    } else if !cfg!(windows)
                        && !raw_exe.contains('/')
                        && raw_exe.matches('.').count() >= 2
                        && !raw_exe.to_ascii_lowercase().ends_with(".appimage")
                    {
                        (LaunchKind::Flatpak, "flatpak".into(), Some(raw_exe))
                    } else {
                        (LaunchKind::Native, raw_exe, None)
                    };
                let emu_name = if def_id == "custom" {
                    let custom = modal.emu_name.read(cx).as_str().trim().to_owned();
                    if custom.is_empty() {
                        "Custom".into()
                    } else {
                        custom
                    }
                } else {
                    definition(&def_id)
                        .map(|d| d.name.to_owned())
                        .unwrap_or_else(|| "Custom".into())
                };
                let platform_name = profile
                    .map(|p| p.platform_name.to_owned())
                    .unwrap_or_else(|| "Emulated".into());
                let extensions: Vec<String> = modal
                    .emu_extensions
                    .read(cx)
                    .as_str()
                    .split([',', ' ', ';'])
                    .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                let folder = RomFolder {
                    id: String::new(),
                    name: format!("{emu_name} · {platform_name}"),
                    emulator_id: def_id,
                    profile_id,
                    emulator_name: emu_name,
                    platform_name,
                    launch_kind,
                    executable,
                    flatpak_id,
                    args_template: modal.emu_args.read(cx).as_str().to_owned(),
                    directory: modal.rom_dir.read(cx).as_str().to_owned(),
                    extensions,
                    rom_glob: None,
                    scan_subfolders: true,
                    os: Os::host(),
                };
                modal.busy = true;
                let backend = self.backend.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.save_rom_folder(folder) })
                        .await;
                    this.update(cx, |this, cx| {
                        match result {
                            Ok((report, count)) => {
                                this.sideload_modal = None;
                                this.apply_report(report, cx);
                                let msg = match count {
                                    0 => "ROM folder added (no matching ROMs found yet).".into(),
                                    1 => "ROM folder added (1 game found).".into(),
                                    n => format!("ROM folder added ({n} games found)."),
                                };
                                this.notice(msg, cx);
                            }
                            Err(err) => {
                                if let Some(modal) = &mut this.sideload_modal {
                                    modal.busy = false;
                                    modal.error = Some(err);
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                cx.notify();
            }
        }
    }

    pub(crate) fn remove_sideload_or_emulated_entry(
        &mut self,
        key: String,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.remove_sideload_or_emulated(&key) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(report) => {
                        this.apply_report(report, cx);
                        this.notice("Removed from library.".into(), cx);
                    }
                    Err(err) => this.notice(err, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn delete_rom_folder(&mut self, folder_id: String, cx: &mut Context<Self>) {
        if let Some(modal) = &mut self.sideload_modal {
            if modal.busy {
                return;
            }
            modal.busy = true;
            modal.error = None;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.remove_rom_folder(&folder_id) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(report) => {
                        let folders = this.backend.sideload_store().rom_folders;
                        if let Some(modal) = &mut this.sideload_modal {
                            modal.busy = false;
                            modal.existing_folders = folders;
                        }
                        this.apply_report(report, cx);
                        this.notice("ROM folder removed.".into(), cx);
                    }
                    Err(err) => {
                        if let Some(modal) = &mut this.sideload_modal {
                            modal.busy = false;
                            modal.error = Some(err);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn trigger_srm_import(&mut self, cx: &mut Context<Self>) {
        let env = raesir_backend::emulation::SystemEnv;
        if let Some(path) = raesir_backend::emulation::find_config_file(&env) {
            this_import_srm(self, Some(path), cx);
        } else {
            self.browse_sideload_path(
                "srm_config",
                true,
                false,
                "Choose Steam ROM Manager userConfigurations.json",
                cx,
            );
        }
    }

    pub(crate) fn sideload_modal_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = &self.sideload_modal else {
            return div().into_any_element();
        };
        let is_add_tabs = matches!(state.mode, ModalMode::AddGame | ModalMode::RomFolder);
        let title_text = match &state.mode {
            ModalMode::AddGame | ModalMode::RomFolder => "Add to library",
            ModalMode::EditGame { .. } => "Edit game",
            ModalMode::EditEmulated(_) => "Edit emulated game",
        };
        let submit_label = match &state.mode {
            ModalMode::AddGame => "Add game",
            ModalMode::RomFolder => "Add folder",
            ModalMode::EditGame { .. } | ModalMode::EditEmulated(_) => "Save",
        };

        modal(38., |panel| {
            let panel = panel
                .max_h(relative(0.88))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" {
                        this.submit_sideload_modal(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.25))
                                .child(title_text),
                        )
                        .child(
                            button("close-sideload-modal", "close", false).on_click(cx.listener(
                                |this, _, window, cx| this.close_sideload_modal(window, cx),
                            )),
                        ),
                )
                .when(is_add_tabs, |d| {
                    let game_active = state.mode == ModalMode::AddGame;
                    let rom_active = state.mode == ModalMode::RomFolder;
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.35))
                            .p(rems(0.25))
                            .rounded_full()
                            .bg(rgba(0xffffff10))
                            .child(
                                text_button("tab-add-game", "Add game")
                                    .flex_1()
                                    .justify_center()
                                    .rounded_full()
                                    .py(rems(0.45))
                                    .when(game_active, |b| {
                                        b.bg(rgba(0xffffff24)).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) = &mut this.sideload_modal {
                                            m.mode = ModalMode::AddGame;
                                            m.error = None;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                text_button("tab-rom-folder", "ROM folder / Emulators")
                                    .flex_1()
                                    .justify_center()
                                    .rounded_full()
                                    .py(rems(0.45))
                                    .when(rom_active, |b| {
                                        b.bg(rgba(0xffffff24)).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) = &mut this.sideload_modal {
                                            m.mode = ModalMode::RomFolder;
                                            m.error = None;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                });

            let body = match &state.mode {
                ModalMode::AddGame | ModalMode::EditGame { .. } => {
                    let has_cover = !state.cover.read(cx).as_str().trim().is_empty();
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Executable, script, or folder"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.45))
                                        .child(input_field(
                                            "sideload-target-box",
                                            "sideload-target",
                                            &state.target,
                                            "/path/to/game",
                                            window,
                                            cx,
                                        ))
                                        .child(
                                            text_button("browse-sideload-target", "Browse")
                                                .bg(rgba(0xffffff14))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.browse_sideload_path(
                                                        "target",
                                                        true,
                                                        true,
                                                        "Choose game executable, script, or folder",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Title"))
                                .child(input_field(
                                    "sideload-title-box",
                                    "sideload-title",
                                    &state.title,
                                    "Game title",
                                    window,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Launch arguments (optional)"))
                                .child(input_field(
                                    "sideload-args-box",
                                    "sideload-args",
                                    &state.args,
                                    "--fullscreen",
                                    window,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Working directory (optional)"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.45))
                                        .child(input_field(
                                            "sideload-cwd-box",
                                            "sideload-cwd",
                                            &state.working_dir,
                                            "Defaults to target folder",
                                            window,
                                            cx,
                                        ))
                                        .child(
                                            text_button("browse-sideload-cwd", "Browse")
                                                .bg(rgba(0xffffff14))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.browse_sideload_path(
                                                        "working_dir",
                                                        false,
                                                        true,
                                                        "Choose working directory",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Cover image (optional)"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.45))
                                        .child(input_field(
                                            "sideload-cover-box",
                                            "sideload-cover",
                                            &state.cover,
                                            "Auto-fetched if left empty",
                                            window,
                                            cx,
                                        ))
                                        .child(
                                            text_button("browse-sideload-cover", "Browse")
                                                .bg(rgba(0xffffff14))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.browse_sideload_path(
                                                        "cover",
                                                        true,
                                                        false,
                                                        "Choose cover image",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .when(has_cover, |d| {
                                            d.child(
                                                button("clear-sideload-cover", "close", false)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(m) = &this.sideload_modal {
                                                            m.cover
                                                                .update(cx, |s, cx| s.emplace("", cx));
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                }
                ModalMode::EditEmulated(info) => {
                    let has_cover = !state.cover.read(cx).as_str().trim().is_empty();
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.75))
                        .child(
                            div()
                                .text_size(rems(0.95))
                                .text_color(rgb(0xb4c0ba))
                                .truncate()
                                .child(format!(
                                    "{} · {} — {}",
                                    info.emulator_name, info.platform_name, info.rom_path
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Title"))
                                .child(input_field(
                                    "emu-edit-title-box",
                                    "emu-edit-title",
                                    &state.title,
                                    "Game title",
                                    window,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Launch template"))
                                .child(input_field(
                                    "emu-edit-args-box",
                                    "emu-edit-args",
                                    &state.args,
                                    "{ImagePath}",
                                    window,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("Custom cover image (optional)"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.45))
                                        .child(input_field(
                                            "emu-edit-cover-box",
                                            "emu-edit-cover",
                                            &state.cover,
                                            "Auto-fetched if left empty",
                                            window,
                                            cx,
                                        ))
                                        .child(
                                            text_button("browse-emu-cover", "Browse")
                                                .bg(rgba(0xffffff14))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.browse_sideload_path(
                                                        "cover",
                                                        true,
                                                        false,
                                                        "Choose cover image",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .when(has_cover, |d| {
                                            d.child(
                                                button("clear-emu-cover", "close", false).on_click(
                                                    cx.listener(|this, _, _, cx| {
                                                        if let Some(m) = &this.sideload_modal {
                                                            m.cover
                                                                .update(cx, |s, cx| s.emplace("", cx));
                                                        }
                                                        cx.notify();
                                                    }),
                                                ),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                }
                ModalMode::RomFolder => {
                    let selected_def = definition(&state.selected_emulator);
                    let detected_selected = state
                        .detected
                        .iter()
                        .find(|d| d.definition_id == state.selected_emulator)
                        .cloned();
                    let is_custom = state.selected_emulator == "custom";
                    let show_command_fields =
                        is_custom || detected_selected.is_none() || state.customize_emulator;
                    let multi_profiles = selected_def
                        .filter(|d| d.profiles.len() > 1)
                        .map(|d| d.profiles);

                    div()
                        .id("rom-folder-body")
                        .w_full()
                        .max_h(rems(32.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.75))
                                .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.35))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(field_label("Emulator"))
                                        .when(state.detecting, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(0.35))
                                                    .text_size(rems(0.95))
                                                    .text_color(rgb(0xb4c0ba))
                                                    .child(spinner("detect-emu-spin", 0.95))
                                                    .child("Detecting…"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(rems(0.4))
                                        .children(definitions().iter().enumerate().map(|(i, def)| {
                                            let selected = state.selected_emulator == def.id;
                                            let installed = state
                                                .detected
                                                .iter()
                                                .any(|d| d.definition_id == def.id);
                                            let id = def.id;
                                            let console_tag = match def.id {
                                                "eden" | "ryubing" | "kenji_nx" => Some("Switch"),
                                                "cemu" => Some("Wii U"),
                                                "azahar" => Some("3DS"),
                                                "dolphin" => Some("GC/Wii"),
                                                "melonds" => Some("DS"),
                                                "mgba" => Some("GBA"),
                                                _ => None,
                                            };
                                            div()
                                                .id(("emu-chip", i))
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.4))
                                                .px(rems(0.75))
                                                .py(rems(0.4))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .bg(if selected {
                                                    rgba(0xffffff28)
                                                } else {
                                                    rgba(0xffffff12)
                                                })
                                                .hover(|s| s.bg(rgba(0xffffff22)))
                                                .when(installed, |d| {
                                                    d.child(
                                                        div()
                                                            .size(rems(0.45))
                                                            .rounded_full()
                                                            .bg(rgb(0xf0f8f3)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .when(selected, |d| {
                                                            d.font_weight(FontWeight::SEMIBOLD)
                                                        })
                                                        .child(def.name),
                                                )
                                                .when_some(console_tag, |d, tag| {
                                                    d.child(
                                                        div()
                                                            .text_size(rems(0.95))
                                                            .text_color(rgb(0xb4c0ba))
                                                            .child(tag),
                                                    )
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.select_emulator_in_modal(id, cx);
                                                }))
                                        })),
                                ),
                        )
                        .when_some(multi_profiles, |d, profiles| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.4))
                                    .child(field_label("Console:"))
                                    .children(profiles.iter().enumerate().map(|(i, p)| {
                                        let active = state.selected_profile == p.id;
                                        let pid = p.id;
                                        choice_chip(("emu-profile", i), p.name, active)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_profile_in_modal(pid, cx);
                                            }))
                                    })),
                            )
                        })
                        .when(
                            detected_selected.is_none()
                                && raesir_backend::emulation::installable(&state.selected_emulator),
                            |d| {
                                let emu_id = state.selected_emulator.clone();
                                let emu_name = selected_def
                                    .map_or("emulator", |def| def.name)
                                    .to_owned();
                                let installing = self
                                    .emulator_task
                                    .as_ref()
                                    .is_some_and(|(id, _, _)| id == &emu_id);
                                let busy_any = self.emulator_task.is_some();
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.6))
                                        .px(rems(0.85))
                                        .py(rems(0.55))
                                        .rounded(rems(0.75))
                                        .bg(rgba(0xffffff10))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(rgb(0xdce6e1))
                                                .child(format!("{emu_name} is not installed yet")),
                                        )
                                        .child(
                                            text_button(
                                                "install-selected-emu",
                                                if installing {
                                                    "Installing…"
                                                } else {
                                                    "Install"
                                                },
                                            )
                                            .bg(rgba(0xffffff22))
                                            .when(!busy_any, |b| {
                                                b.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.install_emulator_provider(
                                                        emu_id.clone(),
                                                        cx,
                                                    );
                                                }))
                                            }),
                                        ),
                                )
                            },
                        )
                        .when_some(detected_selected, |d, det| {
                            let info = det
                                .flatpak_id
                                .as_deref()
                                .unwrap_or(det.executable.as_str())
                                .to_owned();
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.6))
                                    .px(rems(0.85))
                                    .py(rems(0.5))
                                    .rounded(rems(0.75))
                                    .bg(rgba(0xffffff12))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(rgb(0xdce6e1))
                                            .child(format!("Detected ({}) · {info}", det.source)),
                                    )
                                    .child(
                                        text_button(
                                            "toggle-emu-customize",
                                            if state.customize_emulator {
                                                "Hide command"
                                            } else {
                                                "Customize"
                                            },
                                        )
                                        .bg(rgba(0xffffff14))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(m) = &mut this.sideload_modal {
                                                m.customize_emulator = !m.customize_emulator;
                                            }
                                            cx.notify();
                                        })),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.3))
                                .child(field_label("ROM folder"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.45))
                                        .child(input_field(
                                            "rom-dir-box",
                                            "rom-dir",
                                            &state.rom_dir,
                                            "/path/to/roms",
                                            window,
                                            cx,
                                        ))
                                        .child(
                                            text_button("browse-rom-dir", "Browse")
                                                .bg(rgba(0xffffff14))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.browse_sideload_path(
                                                        "rom_dir",
                                                        false,
                                                        true,
                                                        "Choose ROM folder",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .when(show_command_fields, |d| {
                            d.when(is_custom, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.3))
                                        .child(field_label("Emulator name"))
                                        .child(input_field(
                                            "emu-name-box",
                                            "emu-name",
                                            &state.emu_name,
                                            "My Emulator",
                                            window,
                                            cx,
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.3))
                                    .child(field_label("Emulator executable or Flatpak ID"))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(rems(0.45))
                                            .child(input_field(
                                                "emu-exe-box",
                                                "emu-exe",
                                                &state.emu_executable,
                                                "/path/to/emulator or org.example.Emu",
                                                window,
                                                cx,
                                            ))
                                            .child(
                                                text_button("browse-emu-exe", "Browse")
                                                    .bg(rgba(0xffffff14))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.browse_sideload_path(
                                                            "emu_executable",
                                                            true,
                                                            false,
                                                            "Choose emulator executable",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.3))
                                    .child(field_label("Command template ({ImagePath}, {Name})"))
                                    .child(input_field(
                                        "emu-args-box",
                                        "emu-args",
                                        &state.emu_args,
                                        "{ImagePath}",
                                        window,
                                        cx,
                                    )),
                            )
                            .when(is_custom, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.3))
                                        .child(field_label("ROM extensions (comma-separated)"))
                                        .child(input_field(
                                            "emu-ext-box",
                                            "emu-ext",
                                            &state.emu_extensions,
                                            "nsp, xci, iso, rvz",
                                            window,
                                            cx,
                                        )),
                                )
                            })
                        })
                        .when(!state.existing_folders.is_empty(), |d| {
                            d.child(
                                div()
                                    .pt(rems(0.45))
                                    .border_t_1()
                                    .border_color(rgba(0xffffff18))
                                    .flex()
                                    .flex_col()
                                    .gap(rems(0.35))
                                    .child(field_label("Configured ROM folders"))
                                    .children(state.existing_folders.iter().enumerate().map(
                                        |(i, folder)| {
                                            let id = folder.id.clone();
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .justify_between()
                                                .gap(rems(0.5))
                                                .px(rems(0.65))
                                                .py(rems(0.35))
                                                .rounded(rems(0.65))
                                                .bg(rgba(0xffffff0c))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(format!(
                                                            "{} — {}",
                                                            folder.name, folder.directory
                                                        )),
                                                )
                                                .child(
                                                    button_tooltip(
                                                        button(
                                                            ("remove-rom-folder", i),
                                                            "trash",
                                                            false,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.delete_rom_folder(
                                                                    id.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                        "Remove ROM folder",
                                                    ),
                                                )
                                        },
                                    )),
                            )
                        }),
                        )
                        .into_any_element()
                }
            };

            let show_srm = state.mode == ModalMode::RomFolder;
            panel
                .child(body)
                .when_some(state.error.clone(), |d, err| {
                    d.child(
                        div()
                            .text_size(rems(0.95))
                            .text_color(rgb(0xffc4ab))
                            .whitespace_normal()
                            .child(err),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.5))
                        .pt(rems(0.25))
                        .child(if show_srm {
                            text_button("import-srm", "Import from SRM")
                                .bg(rgba(0xffffff12))
                                .text_size(rems(0.95))
                                .when(!state.busy, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_srm_import(cx);
                                    }))
                                })
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .child(
                            dialog_actions()
                                .child(
                                    text_button("cancel-sideload", "Cancel").when(
                                        !state.busy,
                                        |b| {
                                            b.on_click(cx.listener(|this, _, window, cx| {
                                                this.close_sideload_modal(window, cx);
                                            }))
                                        },
                                    ),
                                )
                                .child(
                                    text_button("submit-sideload", submit_label)
                                        .bg(rgba(0xffffff24))
                                        .text_color(rgb(0xf0f8f3))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .when(state.busy, |b| {
                                            b.child(spinner("sideload-submit-spin", 1.1))
                                        })
                                        .when(!state.busy, |b| {
                                            b.on_click(cx.listener(|this, _, window, cx| {
                                                this.submit_sideload_modal(window, cx);
                                            }))
                                        }),
                                ),
                        ),
                )
        })
        .into_any_element()
    }
}

fn this_import_srm(launcher: &mut Launcher, path: Option<PathBuf>, cx: &mut Context<Launcher>) {
    if let Some(modal) = &mut launcher.sideload_modal {
        if modal.busy {
            return;
        }
        modal.busy = true;
        modal.error = None;
    }
    let backend = launcher.backend.clone();
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { backend.import_srm(path) })
            .await;
        this.update(cx, |this, cx| {
            match result {
                Ok((report, summary)) => {
                    let total = summary.folders_added + summary.folders_updated;
                    if total == 0 {
                        if let Some(modal) = &mut this.sideload_modal {
                            modal.busy = false;
                            modal.error = Some(
                                summary
                                    .errors
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| {
                                        "No active Glob parsers were found in Steam ROM Manager."
                                            .into()
                                    }),
                            );
                        }
                    } else {
                        this.sideload_modal = None;
                        this.apply_report(report, cx);
                        this.notice(
                            format!(
                                "Imported {total} folder(s) ({} games) from Steam ROM Manager.",
                                summary.games_found
                            ),
                            cx,
                        );
                    }
                }
                Err(err) => {
                    if let Some(modal) = &mut this.sideload_modal {
                        modal.busy = false;
                        modal.error = Some(err);
                    }
                }
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
    cx.notify();
}
